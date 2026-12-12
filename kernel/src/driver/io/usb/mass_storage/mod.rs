use spin::mutex::Mutex;

use crate::{
    driver::io::{
        block::{BlockDevice, BlockError},
        usb::{
            mass_storage::scsi::{CommandBlockWrapper, CommandStatusWrapper},
            xhci::{
                device::XHCIDevice,
                ring::wait_for_transfer_event,
                trb::{TRB_IOC, data_trb},
            },
        },
    },
    println,
};

#[cfg(target_arch = "aarch64")]
use crate::arch::aarch64::paging::{alloc_dma_frame, dealloc_dma_frame};

#[cfg(target_arch = "x86_64")]
use crate::arch::x86_64::paging::{alloc_dma_frame, dealloc_dma_frame};

pub mod scsi;

pub struct USBMassStorageDevice {
    pub device: Mutex<XHCIDevice>,
    pub sector_size: u32,
    pub capacity_sectors: u64,
}

impl USBMassStorageDevice {
    pub fn initialize(&mut self) {}

    pub fn bot_read(&self, cbw: CommandBlockWrapper) -> Option<(CommandStatusWrapper, *const u8)> {
        let mut device = self.device.lock();
        let event_ring = device.event_ring.clone();
        let mut frames: [(u64, *mut u8); 3] = [(0, 0 as *mut u8); 3];
        for n in 0..3 {
            if let Some(frame) = alloc_dma_frame() {
                frames[n] = frame;
            } else {
                println!("USB Mass Storage Error: Could not allocate DMA frame");
                return None;
            }
        }

        let (cbw_phys, cbw_virt) = frames[0];
        let (output_phys, output_virt) = frames[1];
        let (status_phys, status_virt) = frames[2];

        unsafe {
            core::ptr::write_volatile(cbw_virt as *mut CommandBlockWrapper, cbw);
        }

        device.bulk_out.enqueue(data_trb(
            cbw_phys,
            size_of::<CommandBlockWrapper>() as u32,
            TRB_IOC,
            Some(false),
        ));
        device
            .regs
            .ring_doorbell(device.slot_id as u16, device.ep_out as u32 + 1);

        {
            let mut ev = event_ring.lock();
            if !wait_for_transfer_event(&mut ev, &device.regs, |_| {}) {
                dealloc_dma_frame(cbw_phys);
                return None;
            };
        }

        dealloc_dma_frame(cbw_phys);

        device.bulk_in.enqueue(data_trb(
            output_phys,
            cbw.data_transfer_length,
            TRB_IOC,
            Some(true),
        ));
        device
            .bulk_in
            .enqueue(data_trb(status_phys, 13, TRB_IOC, Some(true)));
        device
            .regs
            .ring_doorbell(device.slot_id as u16, device.ep_in as u32 + 1);

        {
            let mut ev = event_ring.lock();
            if !wait_for_transfer_event(&mut ev, &device.regs, |_| {}) {
                return None;
            };
        }

        {
            let mut ev = event_ring.lock();
            if !wait_for_transfer_event(&mut ev, &device.regs, |_| {}) {
                return None;
            };
        }

        let csw = unsafe { *(status_virt as *const CommandStatusWrapper) };

        if csw.signature != 0x5342_5355 || csw.tag != cbw.tag || csw.status != 0 {
            return None;
        }

        dealloc_dma_frame(status_phys);

        return Some((csw, output_virt));
    }
}

impl BlockDevice for USBMassStorageDevice {
    fn device_type(&self) -> &str {
        "usb-mass-storage"
    }
    fn read_sectors(
        &self,
        _sector: u64,
        _count: u32,
        _buffer: &mut [u8],
    ) -> Result<(), BlockError> {
        Err(BlockError::SystemError)
    }
    fn write_sectors(&self, _sector: u64, _count: u32, _buffer: &[u8]) -> Result<(), BlockError> {
        Err(BlockError::SystemError)
    }
    fn sector_size(&self) -> u32 {
        self.sector_size
    }
    fn capacity_sectors(&self) -> u64 {
        self.capacity_sectors
    }
}

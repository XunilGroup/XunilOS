use crate::driver::io::{
    block::{BlockDevice, BlockError},
    usb::xhci::device::XHCIDevice,
};

pub mod scsi;

pub struct USBMassStorageDevice {
    _device: XHCIDevice,
    sector_size: u32,
    capacity_sectors: u64,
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

use core::sync::atomic::Ordering;

use spin::mutex::Mutex;
use x86_64::{
    PhysAddr, VirtAddr,
    registers::control::Cr3,
    structures::paging::{
        FrameAllocator, FrameDeallocator, Mapper, OffsetPageTable, Page, PageTable, PageTableFlags,
        PhysFrame, Size4KiB,
    },
};

pub const MMIO_VIRT_BASE: u64 = 0xFFFF_FF00_0000_0000;

use crate::arch::arch::{HHDM_OFFSET, XunilFrameAllocator, safe_lock};

unsafe fn active_level_4_table(mem_offset: VirtAddr) -> &'static mut PageTable {
    let (level_4_table, _) = Cr3::read();

    let physical_addr = level_4_table.start_address();
    let virtual_addr = mem_offset + physical_addr.as_u64();
    let page_table_ptr: *mut PageTable = virtual_addr.as_mut_ptr();

    unsafe { &mut *page_table_ptr }
}

pub unsafe fn initialize_paging_x86_64(
    physical_memory_offset: VirtAddr,
) -> OffsetPageTable<'static> {
    unsafe {
        let level_4_table = active_level_4_table(physical_memory_offset);
        OffsetPageTable::new(level_4_table, physical_memory_offset)
    }
}

unsafe impl<'a> FrameAllocator<Size4KiB> for XunilFrameAllocator<'a> {
    fn allocate_frame(&mut self) -> Option<PhysFrame<Size4KiB>> {
        if let Some(addr) = self.dealloc_frames_cons.dequeue() {
            return Some(PhysFrame::containing_address(PhysAddr::new(addr)));
        }

        while self.region_index < self.usable_region_count {
            let region = self.usable_regions[self.region_index];
            let frame_count = region.length / 4096;

            if self.region_offset < frame_count as usize {
                let addr = region.base + (self.region_offset as u64 * 4096);
                self.region_offset += 1;

                let hhdm_offset = HHDM_OFFSET.load(core::sync::atomic::Ordering::Relaxed);

                unsafe {
                    core::ptr::write_bytes((addr + hhdm_offset) as *mut u8, 0, 4096);
                }

                return Some(PhysFrame::containing_address(PhysAddr::new(addr)));
            }

            self.region_index += 1;
            self.region_offset = 0;
        }

        None
    }
}

impl<'a> FrameDeallocator<Size4KiB> for XunilFrameAllocator<'a> {
    unsafe fn deallocate_frame(&mut self, frame: PhysFrame<Size4KiB>) {
        let virt = frame.start_address().as_u64() + HHDM_OFFSET.load(Ordering::Relaxed);
        unsafe { core::ptr::write_bytes(virt as *mut u8, 0, frame.size() as usize) };
        let _ = self
            .dealloc_frames_prod
            .enqueue(frame.start_address().as_u64());
    }
}

impl<'a> XunilFrameAllocator<'a> {
    unsafe fn allocate_contagious_frames(&mut self, count: u64) -> Option<PhysFrame<Size4KiB>> {
        while self.region_index < self.usable_region_count {
            let region = self.usable_regions[self.region_index];
            let frame_count = region.length / 4096;

            if (self.region_offset as u64) + count <= frame_count {
                let start = region.base + (self.region_offset as u64 * 4096);
                let hhdm_offset = HHDM_OFFSET.load(core::sync::atomic::Ordering::Relaxed);

                unsafe {
                    core::ptr::write_bytes(
                        (start + hhdm_offset) as *mut u8,
                        0,
                        count as usize * 4096,
                    );
                }

                self.region_offset += count as usize;
                return Some(PhysFrame::containing_address(PhysAddr::new(start)));
            }

            self.region_index += 1;
            self.region_offset = 0;
        }

        return None;
    }
}

pub fn create_and_map_multiple_pages(
    mapper: &mut OffsetPageTable,
    page_count: u64,
    base: u64,
    flags: PageTableFlags,
) {
    safe_lock(|| {
        let mut frame_allocator = FRAME_ALLOCATOR_X86_64.lock();

        for i in 0..page_count {
            let frame = frame_allocator.allocate_frame().unwrap();

            let virt_addr = VirtAddr::new(base + i as u64 * 4096);
            let page = Page::<Size4KiB>::containing_address(virt_addr);

            unsafe {
                mapper
                    .map_to(page, frame, flags, &mut *frame_allocator)
                    .unwrap()
                    .flush();
            }
        }
        drop(frame_allocator);
    });
}

pub fn map_mmio(base: u64, mapper: &mut OffsetPageTable, size: u64) {
    safe_lock(|| {
        let mut frame_allocator = FRAME_ALLOCATOR_X86_64.lock();

        let pages = size / 4096;

        for i in 0..pages {
            let frame = PhysFrame::containing_address(PhysAddr::new(base + i * 4096));

            let virt_addr = VirtAddr::new(MMIO_VIRT_BASE + base + i as u64 * 4096);
            let page = Page::<Size4KiB>::containing_address(virt_addr);

            unsafe {
                mapper
                    .map_to(
                        page,
                        frame,
                        PageTableFlags::PRESENT
                            | PageTableFlags::WRITABLE
                            | PageTableFlags::NO_CACHE
                            | PageTableFlags::WRITE_THROUGH
                            | PageTableFlags::NO_EXECUTE,
                        &mut *frame_allocator,
                    )
                    .unwrap()
                    .flush();
            }
        }
        drop(frame_allocator);
    });
}

pub fn alloc_dma_frame() -> Option<(u64, *mut u8)> {
    safe_lock(|| {
        let mut fa = FRAME_ALLOCATOR_X86_64.lock();
        let frame = fa.allocate_frame()?;
        let phys = frame.start_address().as_u64();
        let virt = phys + HHDM_OFFSET.load(Ordering::Relaxed);
        unsafe { core::ptr::write_bytes(virt as *mut u8, 0, frame.size() as usize) };
        Some((phys, virt as *mut u8))
    })
}

pub fn dealloc_dma_frame(phys: u64) {
    safe_lock(|| {
        let mut fa = FRAME_ALLOCATOR_X86_64.lock();

        unsafe { fa.deallocate_frame(PhysFrame::containing_address(PhysAddr::new(phys))) };
    })
}

pub fn allocate_contagious_frames(count: u64) -> Option<u64> {
    safe_lock(|| {
        let mut fa = FRAME_ALLOCATOR_X86_64.lock();

        unsafe {
            fa.allocate_contagious_frames(count)
                .map(|val| val.start_address().as_u64())
        }
    })
}

pub static FRAME_ALLOCATOR_X86_64: Mutex<XunilFrameAllocator> =
    Mutex::new(XunilFrameAllocator::new());

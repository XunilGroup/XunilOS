pub mod dtb;
pub mod heap;
pub mod init;
pub mod interrupts;
pub mod paging;

#[inline]
pub fn aarch64_memory_barrier() {
    unsafe { core::arch::asm!("dsb ishst") }
}

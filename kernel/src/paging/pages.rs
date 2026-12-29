/*
 * Contains the interface definition for an Interrupt Service Routine (ISR).
 * This must be implemented by a device driver if it needs to handle interrupts.
 * The ISR is registered using the `register()` function in `intdispatcher.rs`.
 *
 * Author: Michael Schoetter, Heinrich Heine University Duesseldorf, 2024-01-24
 *         Fabian Ruhland, Heinrich Heine University Duesseldorf, 2026-05-27
 * License: GPLv3
 */
use alloc::boxed::Box;
use alloc::vec::Vec;
use bitflags::bitflags;
use core::arch::asm;
use core::{fmt, ptr};
use crate::allocator::noop::NoOpAllocator;
use crate::consts::{PAGE_SIZE, STACK_SIZE, USER_CODE_VIRT_START, USER_STACK_VIRT_START};
use crate::device::terminal::framebuffer;
use crate::interrupt::isr::ISR;
use crate::interrupt::dispatcher::{IntVectors, InterruptVector};
use crate::paging::frames::{PhysAddr, FRAME_ALLOCATOR};
use usrlib::once::Once;


/// Global reference to kernel page tables.
/// These are initialized once during boot and remain valid as long as the operating system runs.
static KERNEL_PAGE_TABLES: Once<&'static mut PageTable> = Once::new();

/// Get a reference to the kernel page tables.
/// During the first call to this function, the pages tables are created and initialized.
/// CAUTION: This means, that this function should only be called
///          after the page frame allocator has been initialized.
pub fn kernel_page_tables() -> &'static mut PageTable {
    KERNEL_PAGE_TABLES.init(|| {
        create_kernel_mapping()
    });

    // This is somewhat tricky:
    // The `Once` stores a mutable reference to the page tables and hands out a const reference to this mutable reference.
    // We need to convert the const reference to a mutable one, by calling `get_mut()`.
    unsafe {
        KERNEL_PAGE_TABLES.get_mut().unwrap()
    }
}

/// Number of entries in a page table.
const PAGE_TABLE_ENTRIES: usize = 512;

bitflags! {
    #[derive(Debug)]
    /// Flags for a page table entry.
    pub struct PageFlags: u64 {
        const PRESENT = 1 << 0;
        const WRITEABLE = 1 << 1;
        const USER_ACCESSIBLE = 1 << 2;
        const WRITE_THROUGH = 1 << 3;
        const CACHE_DISABLE = 1 << 4;
        const ACCESSED = 1 << 5;
        const DIRTY = 1 << 6;
        const HUGE_PAGE = 1 << 7;
        const GLOBAL = 1 << 8;
    }
}

impl PageFlags {
    /// Flags used for page table entries referring to kernel memory (i.e., not accessible from user space).
    fn kernel_flags() -> Self {
        PageFlags::PRESENT | PageFlags::WRITEABLE | PageFlags::USER_ACCESSIBLE
    }

    /// Flags used for page table entries referring to user space memory (e.g., user stack, application code).
    fn user_flags() -> Self {
        PageFlags::PRESENT | PageFlags::WRITEABLE | PageFlags::USER_ACCESSIBLE
    }
}

#[repr(transparent)]
#[derive(Copy, Clone)]
/// Represents an entry inside a page table.
/// Each page table is made up of 512 of these 64-bit wide entries.
pub struct PageTableEntry(u64);

impl PageTableEntry {
    /// Create a new page table entry from the given physical address and flags
    fn new(addr: PhysAddr, flags: PageFlags) -> Self {
        let addr: u64 = addr.into();
        Self(addr | flags.bits())
    }

    /// Overwrite the physical address and flags of the page table entry
    pub fn set(&mut self, addr: PhysAddr, flags: PageFlags) {
        *self = PageTableEntry::new(addr, flags);
    }

    /// Get the physical address that the page table entry refers to
    pub fn addr(&self) -> PhysAddr {
        PhysAddr::new(self.0 & 0x000f_ffff_ffff_f000)
    }

    /// Get the flags of the page table entry
    pub fn flags(&self) -> PageFlags {
        PageFlags::from_bits_truncate(self.0)
    }

    /// Map existing frames in a level 1 page table.
    /// This function is used by `map()` and must not be called on higher level page tables.
    fn map_user_existing_frames(&mut self, pt_start_index: usize, pages_to_alloc: usize, start_frame_addr: PhysAddr) {
        // `self` refers to the first entry of the level 1 page table.
        let table = unsafe { &mut *(self as *mut PageTableEntry as *mut PageTable) };

        for i in 0..pages_to_alloc {
            let frame_addr = start_frame_addr + i * PAGE_SIZE;
            table.entries[pt_start_index + i].set(frame_addr, PageFlags::user_flags());
        }
    }
}

impl fmt::Debug for PageTableEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[addr={:?}, flags={:?}]", self.addr(), self.flags())
    }
}

#[repr(transparent)]
/// A page table made up of 512 entries.
pub struct PageTable {
    entries: [PageTableEntry; PAGE_TABLE_ENTRIES],
}

impl PageTable {
    /// Create a page table by allocating a 4 KiB page frame.
    /// A page frame is exactly the size of a page table (512 entries * 64 byte = 4096 byte = 4 KiB).
    /// The address of the page frame is converted to a `PageTable` reference and returned.
    /// CAUTION: Page tables are not dropped automatically.
    fn new<'a>() -> Option<&'a mut PageTable> {
        unsafe {
            FRAME_ALLOCATOR.lock()
                .alloc_block(1)?
                .as_mut_ptr::<PageTable>()
                .as_mut()
        }
    }

    /// Get the start address of this page table.
    pub fn as_phys_addr(&self) -> PhysAddr {
        PhysAddr::new(ptr::from_ref(self) as u64)
    }

    /// Recursive function to map memory inside a virtual address space.
    /// If kernel is `true`, an identity mapping of `virt_addr` is created.
    /// This is used to map the kernel (and physical memory) into an address space.
    /// If kernel is `false`, new page frames are allocated and mapped to `virt_addr`,
    /// unless `phys_start` is `Some`, in which case the existing physical frames starting
    /// at that address are mapped to `virt_addr` instead.
    /// The `level` should start at 4 and is decreased with each recursion until the last page table level is reached.
    /// Missing page tables are allocated as needed.
    fn map(&mut self, virt_addr: u64, num_pages: usize, level: usize, kernel: bool, device: bool, phys_start: Option<PhysAddr>) -> usize {
        let flags = || {
            if kernel {
                PageFlags::kernel_flags()
            } else {
                PageFlags::user_flags()
            }
        };

        // shifts the virt_addr to get the index into the page table
        let shift = 12 + 9 * (level - 1);
        let mut index = ((virt_addr >> shift) & 0x1ff) as usize;
        let mut addr = virt_addr;
        let mut mapped = 0;

        while mapped < num_pages && index < PAGE_TABLE_ENTRIES {
            if level == 1 && phys_start.is_some() {
                let count = core::cmp::min(num_pages - mapped, PAGE_TABLE_ENTRIES - index);
                self.entries[0].map_user_existing_frames(index, count, phys_start.unwrap() + mapped * PAGE_SIZE);

                mapped += count;
                addr += (count * PAGE_SIZE) as u64;
                index += count;
                continue;
            }

            let entry = &mut self.entries[index];

            if level == 1 {
                if !(kernel && addr == 0) {
                    // If the parameter kernel is set to true, an identity mapping (1:1) should be created.
                    let frame = if kernel {
                        PhysAddr::new(addr)
                    } else {
                        unsafe { FRAME_ALLOCATOR.lock().alloc_block(1) }
                            .expect("Failed to allocate page frame")
                    };
                    let mut page_flags = flags();

                    // Disable caching for framebuffer
                    // If the parameter device is set to true, the CACHE_DISABLE should be set as well, but only on lowest level page tables.
                    if device {
                        page_flags |= PageFlags::CACHE_DISABLE;
                    }
                    entry.set(frame, page_flags);
                }

                mapped += 1;
                addr += PAGE_SIZE as u64;
            } else {
                // Allocate table
                // If page tables on the higher levels do not exist yet, they should be created by allocating a new page frame
                if !entry.flags().contains(PageFlags::PRESENT) {
                    let table = PageTable::new().expect("Failed to allocate page table");
                    entry.set(table.as_phys_addr(), flags());
                }

                let table = unsafe { entry.addr().as_mut_ptr::<PageTable>().as_mut().unwrap() };
                let next_phys_start = phys_start.map(|start| start + mapped * PAGE_SIZE);
                let count = table.map(addr, num_pages - mapped, level - 1, kernel, device, next_phys_start);

                mapped += count;
                addr += (count * PAGE_SIZE) as u64;
            }

            index += 1;
        }

        mapped
    }
}

/// Read the CR3 register and return a reference to the currently active page map level 4 (PML4).
pub fn read_cr3() -> &'static mut PageTable {
    let value: u64;
    unsafe {
        asm!("mov {}, cr3", out(reg) value)
    }

    unsafe {
        PhysAddr::new(value & 0xffff_ffff_ffff_f000)
            .as_mut_ptr::<PageTable>()
            .as_mut()
            .unwrap()
    }
}

/// Load the given page map level 4 (PML4) into the CR3 register.
pub unsafe fn write_cr3(pml4: &PageTable) {
    let addr: u64 = ptr::from_ref(pml4) as u64;
    unsafe {
        asm!("mov cr3, {}", in(reg) addr);
    }
}

/// Create a new Page Map Level 4 (PML4) and initialize it with a mapping of the full physical memory.
/// CAUTION: This only maps real physical memory. Device memory like the framebuffer must be mapped manually afterward.
pub fn create_kernel_mapping() -> &'static mut PageTable {
    let max_phys_addr = FRAME_ALLOCATOR.lock().max_phys_addr();
    let num_pages = (max_phys_addr.raw() as usize + PAGE_SIZE - 1) / PAGE_SIZE;

    let pml4 = PageTable::new().expect("Failed to allocate frame for PML4!");
    pml4.map(0, num_pages, 4, true, false, None);

    pml4
}

/// Map kernel mapping, framebuffer, user stack.
pub fn create_user_mapping() -> (&'static mut PageTable, Vec<u64, NoOpAllocator>) {
    let pml4 = create_kernel_mapping();
    unsafe {
        map_framebuffer(pml4);
        let user_stack = map_user_stack(pml4);
        (pml4, user_stack)
    }
}

/// Create an identity (1:1) mapping for the framebuffer in the given virtual address space.
pub unsafe fn map_framebuffer(pml4_table: &mut PageTable) {
    let framebuffer = framebuffer().lock();
    let num_pages = (framebuffer.size_in_bytes() + PAGE_SIZE - 1) / PAGE_SIZE;

    pml4_table.map(framebuffer.address(), num_pages, 4, true, true, None);
}

/// Create a mapping for the user stack in the given virtual address space.
/// The stack is mapped to the address range [USER_STACK_VIRT_START, USER_STACK_VIRT_END).
/// Physical page frames for the stack are automatically allocated.
pub unsafe fn map_user_stack(pml4_table: &mut PageTable) -> Vec<u64, NoOpAllocator> {
    let stack_size = STACK_SIZE / size_of::<u64>();
    let num_pages = STACK_SIZE.div_ceil(PAGE_SIZE);

    pml4_table.map(USER_STACK_VIRT_START as u64, num_pages, 4, false, false, None);

    unsafe {
        Vec::<u64, NoOpAllocator>::from_raw_parts_in(
            USER_STACK_VIRT_START as *mut u64,
            stack_size,
            stack_size,
            NoOpAllocator::new()
        )
    }
}


/// Create a mapping for application code/data in the given virtual address space.
/// The application is mapped to the address USER_CODE_VIRT_START.
/// It must already be loaded into the physical memory, given by `app_data_start` and `app_data_len`.
pub unsafe fn map_user_app(pml4_table: &mut PageTable, app_data_start: PhysAddr, app_data_len: usize) {
    let app_pages = app_data_len.div_ceil(PAGE_SIZE);
    log::debug!("Mapping user app ({} pages) into address space [PML4 = 0x{:x}]", app_pages, pml4_table.as_phys_addr().raw());

    pml4_table.map(USER_CODE_VIRT_START as u64, app_pages, 4, false, false, Some(app_data_start));
}



struct PageFaultISR;

impl ISR for PageFaultISR {
    /// PageFault interrupt handler.
    fn trigger(&self) {
        let cr2: u64;

        unsafe {
            asm!("mov {}, cr2", out(reg) cr2);
        }

        panic!("Page fault at address: {:#x}", cr2);
    }
}

/// Register the pagefault interrupt handler with the interrupt dispatcher.
pub fn plugin() {
    IntVectors::register(InterruptVector::PageFault, Box::new(PageFaultISR));
}

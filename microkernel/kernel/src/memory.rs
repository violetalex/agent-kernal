//! 物理内存管理：bump 帧分配器（从 bootloader 提供的内存映射分配 4KiB 物理帧）。

use bootloader_api::info::{MemoryRegion, MemoryRegionKind};
use x86_64::structures::paging::{
    FrameAllocator, Mapper, OffsetPageTable, Page, PageTable, PageTableFlags, PhysFrame, Size4KiB,
};
use x86_64::{PhysAddr, VirtAddr};

const PAGE_SIZE: u64 = 4096;

fn align_up(addr: u64, align: u64) -> u64 {
    (addr + align - 1) & !(align - 1)
}

fn align_down(addr: u64, align: u64) -> u64 {
    addr & !(align - 1)
}

/// 简单的 bump 帧分配器：按顺序从 usable 内存区分配帧，不回收。
pub struct BumpFrameAllocator {
    memory_map: &'static [MemoryRegion],
    region_index: usize,
    next_addr: u64,
}

impl BumpFrameAllocator {
    pub fn init(memory_map: &'static [MemoryRegion]) -> Self {
        Self {
            memory_map,
            region_index: 0,
            next_addr: 0,
        }
    }
}

unsafe impl FrameAllocator<Size4KiB> for BumpFrameAllocator {
    fn allocate_frame(&mut self) -> Option<PhysFrame> {
        loop {
            if self.region_index >= self.memory_map.len() {
                return None;
            }
            let region = &self.memory_map[self.region_index];
            if region.kind == MemoryRegionKind::Usable {
                let start = align_up(region.start, PAGE_SIZE);
                let end = align_down(region.end, PAGE_SIZE);
                if self.next_addr < start {
                    self.next_addr = start;
                }
                if self.next_addr < end {
                    let frame = PhysFrame::containing_address(PhysAddr::new(self.next_addr));
                    self.next_addr += PAGE_SIZE;
                    return Some(frame);
                }
            }
            self.region_index += 1;
            self.next_addr = 0;
        }
    }
}

/// 为任务创建独立地址空间（新的 PML4）：
///   1) 复制 bootloader 的 PML4 高半区条目（内核 image/HHDM/内核栈/帧缓冲等，supervisor）
///   2) 堆（0x444444440000）：supervisor（共享）
///   3) 任务代码（code_virt）+ 用户栈（stack_virt）：user（每任务私有）
/// 返回新 PML4 的物理帧（即 CR3）。
pub fn create_address_space(
    frame_allocator: &mut impl FrameAllocator<Size4KiB>,
    phys_mem_offset: VirtAddr,
    code_virt: VirtAddr,
    code_frame: PhysFrame<Size4KiB>,
    stack_virt: VirtAddr,
    stack_frames: &[PhysFrame<Size4KiB>],
) -> PhysFrame<Size4KiB> {
    let pml4_frame = frame_allocator.allocate_frame().expect("pml4");
    let pml4_virt = phys_mem_offset + pml4_frame.start_address().as_u64();
    let pml4: &mut PageTable = unsafe { &mut *(pml4_virt.as_mut_ptr()) };
    pml4.zero();

    // 1. 复制 bootloader 的 PML4 高半区条目（index 1..512），保留内核/HHDM/栈/帧缓冲映射
    let (boot_pml4_frame, _) = x86_64::registers::control::Cr3::read();
    let boot_pml4: &PageTable = unsafe {
        &*(phys_mem_offset + boot_pml4_frame.start_address().as_u64()).as_ptr::<PageTable>()
    };
    for i in 1..512 {
        pml4[i] = boot_pml4[i].clone();
    }

    let mut mapper = unsafe { OffsetPageTable::new(pml4, phys_mem_offset) };
    let usr = PageTableFlags::PRESENT | PageTableFlags::WRITABLE | PageTableFlags::USER_ACCESSIBLE;

    // 2. 任务代码（4KB，user，在低半区 PML4[0] 下）
    let code_page = Page::<Size4KiB>::containing_address(code_virt);
    unsafe {
        mapper.map_to(code_page, code_frame, usr, frame_allocator).expect("code").flush();
    }
    // 3. 任务用户栈（4KB × N，user）
    for (i, f) in stack_frames.iter().enumerate() {
        let virt = stack_virt + (i as u64) * 0x1000;
        let page = Page::<Size4KiB>::containing_address(virt);
        unsafe {
            mapper.map_to(page, *f, usr, frame_allocator).expect("stack").flush();
        }
    }

    pml4_frame
}

//! GDT + TSS：内核/用户段描述符 + 任务状态段（RSP0 指向当前任务的内核栈）。
//!
//! 布局：空、内核代码(0x08)、内核数据(0x10)、用户数据(0x1b)、用户代码(0x23)、TSS。

use core::ptr::addr_of_mut;
use x86_64::instructions::segmentation::{Segment, CS, DS, SS};
use x86_64::instructions::tables::load_tss;
use x86_64::structures::gdt::{Descriptor, GlobalDescriptorTable};
use x86_64::structures::tss::TaskStateSegment;
use x86_64::VirtAddr;

#[allow(dead_code)]
pub const KERNEL_CS: u16 = 0x08;
#[allow(dead_code)]
pub const KERNEL_DS: u16 = 0x10;
pub const USER_SS: u16 = 0x1b; // 用户数据段（RPL=3）
pub const USER_CS: u16 = 0x23; // 用户代码段（RPL=3）

static mut GDT: GlobalDescriptorTable = GlobalDescriptorTable::new();
static mut TSS: TaskStateSegment = TaskStateSegment::new();

/// 初始化并加载 GDT 和 TSS。
pub fn init() {
    unsafe {
        let gdt = &mut *addr_of_mut!(GDT);
        let kernel_code = gdt.append(Descriptor::kernel_code_segment());
        let kernel_data = gdt.append(Descriptor::kernel_data_segment());
        let _user_data = gdt.append(Descriptor::user_data_segment());
        let _user_code = gdt.append(Descriptor::user_code_segment());
        let tss = &*addr_of_mut!(TSS);
        let tss_selector = gdt.append(Descriptor::tss_segment(tss));

        // 加载 GDT 并重载段寄存器（CS/DS/SS 仍指向内核段）
        (&*addr_of_mut!(GDT)).load();
        CS::set_reg(kernel_code);
        DS::set_reg(kernel_data);
        SS::set_reg(kernel_data);

        // 加载 TSS
        load_tss(tss_selector);
    }
}

/// 设置 TSS 的 RSP0（ring 0 内核栈顶）。每次任务切换时更新为下一个任务的内核栈。
pub fn set_rsp0(stack_top: VirtAddr) {
    unsafe {
        (&mut *addr_of_mut!(TSS)).privilege_stack_table[0] = stack_top;
    }
}

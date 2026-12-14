//! 中断：IDT + 异常处理器 + PIC 重映射 + PIT 定时器。

use core::sync::atomic::AtomicU64;
use x86_64::instructions::port::Port;
use x86_64::structures::idt::{
    InterruptDescriptorTable, InterruptStackFrame, PageFaultErrorCode,
};

pub const PIC_1_OFFSET: u8 = 0x20;
pub const PIC_2_OFFSET: u8 = 0x28;

/// IDT（static mut，通过原始指针取 &'static mut，规避 edition 2024 的引用限制）
static mut IDT: InterruptDescriptorTable = InterruptDescriptorTable::new();

/// 定时器 tick 计数（原子，避免 static mut）
pub static TICKS: AtomicU64 = AtomicU64::new(0);

pub fn init() {
    let idt: &'static mut InterruptDescriptorTable =
        unsafe { &mut *core::ptr::addr_of_mut!(IDT) };

    // 1. 登记异常/中断处理器
    idt.breakpoint.set_handler_fn(breakpoint_handler);
    idt.double_fault.set_handler_fn(double_fault_handler);
    idt.general_protection_fault.set_handler_fn(gp_handler);
    idt.page_fault.set_handler_fn(page_fault_handler);
    // 定时器用裸 stub（完整上下文 + iretq，换特权级），不走 x86-interrupt ABI
    unsafe {
        idt[PIC_1_OFFSET].set_handler_addr(x86_64::VirtAddr::new(crate::task::timer_stub_addr()));
        // 系统调用（int 0x80）：DPL=3，允许 ring 3 触发
        idt[0x80]
            .set_handler_addr(x86_64::VirtAddr::new(crate::task::syscall_stub_addr()))
            .set_privilege_level(x86_64::PrivilegeLevel::Ring3);
    }

    // 2. 重映射 PIC，避免和 CPU 异常向量冲突
    unsafe {
        let mut cmd1: Port<u8> = Port::new(0x20);
        let mut data1: Port<u8> = Port::new(0x21);
        let mut cmd2: Port<u8> = Port::new(0xA0);
        let mut data2: Port<u8> = Port::new(0xA1);
        cmd1.write(0x11);
        cmd2.write(0x11); // ICW1：开始初始化
        data1.write(PIC_1_OFFSET);
        data2.write(PIC_2_OFFSET); // ICW2：向量偏移
        data1.write(4);
        data2.write(2); // ICW3：从片接主片 IRQ2
        data1.write(0x01);
        data2.write(0x01); // ICW4：8086 模式
        data1.write(0xFE); // 只开 IRQ0（定时器），屏蔽其余
        data2.write(0xFF);
    }

    // 3. 加载 IDT
    idt.load();

    // 4. PIT 定时器（约 100Hz）
    unsafe {
        let mut cmd: Port<u8> = Port::new(0x43);
        let mut data: Port<u8> = Port::new(0x40);
        let divisor: u16 = 11932;
        cmd.write(0x34); // 通道0、模式3、二进制
        data.write((divisor & 0xFF) as u8);
        data.write((divisor >> 8) as u8);
    }
}

extern "x86-interrupt" fn breakpoint_handler(stack_frame: InterruptStackFrame) {
    crate::println!(
        "[int] breakpoint at {:#x}",
        stack_frame.instruction_pointer.as_u64()
    );
}

extern "x86-interrupt" fn double_fault_handler(
    stack_frame: InterruptStackFrame,
    _error: u64,
) -> ! {
    crate::println!(
        "[int] double fault at {:#x}",
        stack_frame.instruction_pointer.as_u64()
    );
    loop {}
}

extern "x86-interrupt" fn gp_handler(stack_frame: InterruptStackFrame, error: u64) {
    crate::println!(
        "[int] GP fault at {:#x}, err={:#x}",
        stack_frame.instruction_pointer.as_u64(),
        error
    );
    loop {}
}

extern "x86-interrupt" fn page_fault_handler(
    stack_frame: InterruptStackFrame,
    error: PageFaultErrorCode,
) {
    crate::println!(
        "[int] page fault rip={:#x} rsp={:#x} cr2={:#x} {:?}",
        stack_frame.instruction_pointer.as_u64(),
        stack_frame.stack_pointer.as_u64(),
        x86_64::registers::control::Cr2::read().expect("cr2").as_u64(),
        error
    );
    loop {}
}

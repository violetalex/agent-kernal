//! 微内核（kernel crate）——`bootloader` 引导，64 位长模式。
//!
//! 第 2 步：物理帧分配器 + 堆分配器，让 `Vec`/`Box` 可用。

#![no_std]
#![no_main]
#![feature(alloc_error_handler)]
#![feature(abi_x86_interrupt)]

extern crate alloc;

mod cap;
mod gdt;
mod interrupts;
mod memory;
mod task;

use bootloader_api::config::Mapping;
use bootloader_api::{entry_point, BootInfo, BootloaderConfig};
use core::arch::asm;
use core::arch::global_asm;
use core::fmt::Write;
use core::panic::PanicInfo;
use linked_list_allocator::LockedHeap;
use memory::BumpFrameAllocator;
use x86_64::structures::paging::{
    FrameAllocator, Mapper, OffsetPageTable, Page, PageTableFlags, Size4KiB,
};
use x86_64::VirtAddr;

const COM1: u16 = 0x3F8;

fn serial_write(byte: u8) {
    unsafe {
        // 等 UART 发送保持寄存器空（LSR bit 5），避免高速输出时丢字节
        loop {
            let lsr: u8;
            asm!("in al, dx", in("dx") (COM1 + 5) as u16, out("al") lsr, options(nomem, nostack));
            if lsr & 0x20 != 0 {
                break;
            }
        }
        asm!("out dx, al", in("dx") COM1, in("al") byte, options(nomem, nostack));
    }
}

/// 串口 Writer，实现 core::fmt::Write，供 write!/writeln! 使用
struct SerialWriter;

impl Write for SerialWriter {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for b in s.bytes() {
            serial_write(b);
        }
        Ok(())
    }
}

/// 内核日志宏（#[macro_export] 让 interrupts 模块也能用）
#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => {
        { use core::fmt::Write; let _ = $crate::SerialWriter.write_fmt(format_args!($($arg)*)); }
    };
}
#[macro_export]
macro_rules! println {
    () => { $crate::print!("\r\n") };
    ($($arg:tt)*) => { $crate::print!("{}\r\n", format_args!($($arg)*)) };
}

/// 全局堆分配器
#[global_allocator]
static ALLOCATOR: LockedHeap = LockedHeap::empty();

/// 堆的虚拟地址范围
pub const HEAP_START: usize = 0x_4444_4444_0000;
pub const HEAP_SIZE: usize = 100 * 1024; // 100 KiB

/// 引导配置：请求把物理内存映射到固定高半区偏移（HHDM），
/// 这样内核能通过 `physical_memory_offset` 直接访问物理内存。
const CONFIG: BootloaderConfig = {
    let mut config = BootloaderConfig::new_default();
    config.mappings.physical_memory = Some(Mapping::FixedAddress(0xffff800000000000));
    config
};

// 用户任务代码（ring 3，自包含，会被复制到 U/S=1 的用户代码页）。
// 任务 A：create_endpoint → grant 给任务 B → 循环 send 'A'（每次扣 1 预算）。
//   预算耗尽后打印 '!' 并 exit。
// 任务 B：循环 receive → 打印收到的字符（[A] 形式，证明是经端点收到而非直接打印）。
global_asm!(
    r#"
.global user_task_a
user_task_a:
    mov rax, 2          # syscall 2 = create_endpoint
    int 0x80
    mov rbx, rax        # rbx = cap id（首次为 0）
    mov rax, 9          # syscall 9 = copy（复制给 B，源保留）
    mov rdi, rbx        # cap_id
    mov rsi, 1          # dst = 任务 1（B）
    int 0x80
    mov rax, 12         # syscall 12 = snapshot（检查点：预算 + 能力）
    int 0x80
    1:
    mov rax, 3          # syscall 3 = send（扣 1 预算）
    mov rdi, rbx        # cap_id
    mov rsi, 0x41       # 'A'
    int 0x80
    mov rcx, 0x800000   # 延时（> 定时器周期，给 B 时间接收最后一条）
    2:
    dec rcx
    jnz 2b
    mov rax, 6          # syscall 6 = get_budget
    int 0x80
    test rax, rax       # 预算为 0？
    jnz 1b              # 还有预算，继续
    mov rax, 13         # syscall 13 = restore（回滚预算到快照，调整 SPENT 守恒）
    int 0x80
    mov rax, 8          # syscall 8 = check_invariants（预算/能力/审计校验和）
    int 0x80
    test rax, rax
    mov rdi, 0x46       # 'F'（不变量失败）
    jz 4f
    mov rdi, 0x54       # 'T'（不变量成立）
    4:
    mov rax, 1          # 打印 'T' 或 'F'
    int 0x80
    mov rax, 1          # 打印 '!'
    mov rdi, 0x21
    int 0x80
    mov rax, 0          # syscall 0 = exit
    int 0x80
    3: jmp 3b           # exit 不应返回，兜底死循环
.global user_task_a_end
user_task_a_end:

.global user_task_b
user_task_b:
    1:
    mov rax, 4          # syscall 4 = receive（空则阻塞，直到有消息）
    mov rdi, 0          # cap_id = 0（A 创建的端点）
    int 0x80
    mov rbx, rax        # rbx = 收到的字符
    mov rax, 1          # 打印 '['
    mov rdi, 0x5B
    int 0x80
    mov rax, 1          # 打印收到的字符
    mov rdi, rbx
    int 0x80
    mov rax, 1          # 打印 ']'
    mov rdi, 0x5D
    int 0x80
    jmp 1b
.global user_task_b_end
user_task_b_end:
"#
);

unsafe extern "C" {
    fn user_task_a();
    fn user_task_a_end();
    fn user_task_b();
    fn user_task_b_end();
}

/// 系统调用处理入口（由 syscall_stub 调用）。
/// 约定：rax = 系统调用号，rdi/rsi = 参数，返回值写回 rax。
///   0 = exit
///   1 = print_char(rdi 低字节)
///   2 = create_endpoint() -> cap_id
///   3 = send(cap_id=rdi, msg=rsi) -> 是否成功
///   4 = receive(cap_id=rdi) -> 消息（空则 0）
///   5 = grant(cap_id=rdi, dst=rsi) -> 是否成功
#[unsafe(no_mangle)]
extern "C" fn rust_syscall_handler(ctx: *mut task::Context) -> *mut task::Context {
    let caller = task::current_id();
    unsafe {
        let num = (*ctx).rax;
        let arg1 = (*ctx).rdi;
        let arg2 = (*ctx).rsi;
        match num {
            0 => exit_qemu(),              // 退出整个内核
            1 => serial_write(arg1 as u8), // 打印一个字符
            2 => {
                // create_endpoint：授予调用者新端点能力，返回 cap id
                (*ctx).rax = cap::create_endpoint(caller);
            }
            3 => {
                // send(cap_id, msg)
                (*ctx).rax = cap::send(caller, arg1, arg2) as u64;
            }
            4 => {
                // receive(cap_id)：空则阻塞（重试 int 0x80 + 切到下一个可运行任务）
                match cap::receive(caller, arg1) {
                    cap::Recv::Msg(m) => (*ctx).rax = m,
                    cap::Recv::Empty(ep) => {
                        (*ctx).rip -= 2; // 重新执行 int 0x80（重试 receive）
                        return task::block_current(ctx, ep);
                    }
                    cap::Recv::NoCap => (*ctx).rax = 0,
                }
            }
            5 => {
                // grant(cap_id, dst)：转移（源失去）
                (*ctx).rax = cap::grant(caller, arg2 as usize, arg1) as u64;
            }
            9 => {
                // copy(cap_id, dst)：复制（源保留）
                (*ctx).rax = cap::copy(caller, arg2 as usize, arg1) as u64;
            }
            10 => {
                // revoke(cap_id, target)：撤销
                (*ctx).rax = cap::revoke(arg2 as usize, arg1) as u64;
            }
            6 => {
                // get_budget：返回调用者剩余预算
                (*ctx).rax = cap::get_budget(caller);
            }
            7 => {
                // audit_count：返回审计日志条数
                (*ctx).rax = cap::audit_count() as u64;
            }
            8 => {
                // check_invariants：预算守恒 + 能力守恒 + 审计 append-only
                (*ctx).rax = cap::check_invariants() as u64;
            }
            11 => {
                // audit_read(index)：返回该条目的 op（操作号），越界返回 u64::MAX
                match cap::audit_read(arg1 as usize) {
                    Some((op, _, _)) => (*ctx).rax = op,
                    None => (*ctx).rax = u64::MAX,
                }
            }
            12 => {
                // snapshot：捕获调用者的预算 + 能力集
                (*ctx).rax = cap::snapshot(caller) as u64;
            }
            13 => {
                // restore：回滚调用者的预算 + 能力集
                (*ctx).rax = cap::restore(caller) as u64;
            }
            _ => {
                (*ctx).rax = u64::MAX;
            }
        }
    }
    ctx
}

// 入口：bootloader 在 64 位长模式调用
entry_point!(kernel_main, config = &CONFIG);

fn kernel_main(boot_info: &'static mut BootInfo) -> ! {
    println!("[init] booting...");

    // 保证初始化阶段中断关闭（避免定时器在任务就绪前触发抢占）
    x86_64::instructions::interrupts::disable();

    // 1. 物理帧分配器
    let mut frame_allocator = BumpFrameAllocator::init(&*boot_info.memory_regions);

    // 2. 页表（OffsetPageTable，基于 bootloader 的活动页表 + HHDM 偏移）
    let phys_mem_offset = VirtAddr::new(*boot_info.physical_memory_offset.as_ref().unwrap());
    let mut mapper = init_mapper(phys_mem_offset);

    // 3. 初始化堆
    init_heap(&mut mapper, &mut frame_allocator).expect("heap init failed");
    println!("[init] heap ready: {} bytes at {:#x}", HEAP_SIZE, HEAP_START);

    // 4. 测试堆：分配 Vec 并操作
    let mut v = alloc::vec::Vec::new();
    for i in 0..5 {
        v.push(i * 111);
    }
    v.push(1000);
    let total: i32 = v.iter().sum();
    println!("[heap] Vec len={}, sum={}", v.len(), total);

    let s = alloc::string::String::from("hello from heap");
    println!("[heap] String: {}", s);

    // 5. GDT + TSS（用户段 + RSP0 内核栈）
    gdt::init();
    println!("[init] gdt+tss ready");

    // 6. 每个任务：分配代码帧 + 复制机器码 + 建独立地址空间（内核/堆 supervisor，代码/栈 user）
    spawn_user_task(
        &mut frame_allocator,
        phys_mem_offset,
        USER_CODE_A_ADDR,
        USER_STACK_A_ADDR,
        user_task_a as *const u8,
        user_task_a_end as *const u8,
    );
    spawn_user_task(
        &mut frame_allocator,
        phys_mem_offset,
        USER_CODE_B_ADDR,
        USER_STACK_B_ADDR,
        user_task_b as *const u8,
        user_task_b_end as *const u8,
    );
    println!("[task] spawned 2 ring3 tasks with isolated address spaces");

    // 7. 中断
    interrupts::init();
    println!("[init] interrupts ready");

    // 8. 触发断点异常，验证 IDT 能捕获并返回
    x86_64::instructions::interrupts::int3();
    println!("[int] breakpoint caught (returned)");

    // 9. 抢占式多任务：定时器时间片轮转
    task::run();
}

/// 用户代码地址（每任务独立地址空间里映射为 U/S=1 的页）
const USER_CODE_A_ADDR: usize = 0x400000;
const USER_CODE_B_ADDR: usize = 0x401000;
/// 用户栈地址（每任务独立，16 KiB）
const USER_STACK_A_ADDR: usize = 0x500000;
const USER_STACK_B_ADDR: usize = 0x510000;
const STACK_PAGES: usize = 4;

/// 派生一个用户任务：分配代码帧 + 复制机器码 + 分配用户栈帧 + 建独立地址空间。
fn spawn_user_task(
    frame_allocator: &mut impl FrameAllocator<Size4KiB>,
    phys_mem_offset: VirtAddr,
    code_virt: usize,
    stack_virt: usize,
    code_start: *const u8,
    code_end: *const u8,
) {
    // 1. 代码帧 + 复制机器码（经 HHDM 写物理帧）
    let code_frame = frame_allocator.allocate_frame().expect("code frame");
    let code_dst = (phys_mem_offset + code_frame.start_address().as_u64()).as_mut_ptr::<u8>();
    let len = code_end as usize - code_start as usize;
    unsafe {
        for i in 0..len {
            *code_dst.add(i) = *code_start.add(i);
        }
    }

    // 2. 用户栈帧（16 KiB）
    let mut stack_frames = alloc::vec::Vec::new();
    for _ in 0..STACK_PAGES {
        stack_frames.push(frame_allocator.allocate_frame().expect("stack frame"));
    }

    // 3. 建独立地址空间（内核 identity+HHDM+堆 supervisor，代码+栈 user）
    let cr3 = memory::create_address_space(
        frame_allocator,
        phys_mem_offset,
        VirtAddr::new(code_virt as u64),
        code_frame,
        VirtAddr::new(stack_virt as u64),
        &stack_frames,
    );

    // 4. 派生任务
    let stack_top = stack_virt + STACK_PAGES * 0x1000;
    task::spawn(code_virt, stack_top, cr3.start_address().as_u64());
}

/// 从 CR3 取活动页表，包装成 OffsetPageTable
fn init_mapper(physical_memory_offset: VirtAddr) -> OffsetPageTable<'static> {
    use x86_64::registers::control::Cr3;
    use x86_64::structures::paging::PageTable;

    let (level_4_table_frame, _) = Cr3::read();
    let phys = level_4_table_frame.start_address();
    let virt = physical_memory_offset + phys.as_u64();
    let page_table_ptr: *mut PageTable = virt.as_mut_ptr();
    unsafe { OffsetPageTable::new(&mut *page_table_ptr, physical_memory_offset) }
}

fn init_heap(
    mapper: &mut impl Mapper<Size4KiB>,
    frame_allocator: &mut impl FrameAllocator<Size4KiB>,
) -> Result<(), MapToError<Size4KiB>> {
    let heap_start = VirtAddr::new(HEAP_START as u64);
    let heap_end = heap_start + HEAP_SIZE as u64 - 1u64;
    let start_page = Page::containing_address(heap_start);
    let end_page = Page::containing_address(heap_end);

    for page in Page::range_inclusive(start_page, end_page) {
        let frame = frame_allocator
            .allocate_frame()
            .ok_or(MapToError::FrameAllocationFailed)?;
        let flags = PageTableFlags::PRESENT | PageTableFlags::WRITABLE;
        unsafe {
            mapper.map_to(page, frame, flags, frame_allocator)?.flush();
        }
    }

    unsafe {
        ALLOCATOR.lock().init(HEAP_START as *mut u8, HEAP_SIZE);
    }
    Ok(())
}

use x86_64::structures::paging::mapper::MapToError;

#[allow(dead_code)] // 后续 syscall 退出用
fn exit_qemu() -> ! {
    // QEMU debug-exit：0x10 = 成功
    unsafe {
        asm!("out dx, al", in("dx") 0xf4u16, in("al") 0x10u8, options(nomem, nostack));
    }
    loop {}
}

/// 裸机 panic
#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    println!("PANIC: {}", info);
    loop {}
}

/// 分配失败
#[alloc_error_handler]
fn alloc_error_handler(layout: core::alloc::Layout) -> ! {
    panic!("allocation error: {:?}", layout);
}

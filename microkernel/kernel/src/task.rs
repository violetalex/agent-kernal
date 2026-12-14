//! 任务：抢占式多任务（ring 3 用户态任务 + 定时器中断驱动）。
//!
//! 每个任务有两个栈：
//!   - 用户栈（ring 3）：任务代码运行处
//!   - 内核栈（ring 0）：定时器中断处理时保存上下文（CPU 换特权级会经 TSS.RSP0 切过来）
//!
//! 定时器中断是「换特权级」中断（ring 3 → ring 0），CPU 自动压 5 值
//! （SS/RSP/RFLAGS/CS/RIP），与 iretq 的 5 值弹出对齐，避开 QEMU 同特权级
//! iretq 按 5 值弹出的坑。

use alloc::boxed::Box;
use alloc::vec;
use x86_64::structures::paging::PhysFrame;
use x86_64::PhysAddr;
use alloc::vec::Vec;
use core::arch::global_asm;

/// 完整上下文：15 个通用寄存器 + 中断帧（RIP/CS/RFLAGS/RSP/SS），共 20×8 = 160 字节。
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Context {
    pub(crate) r15: u64,
    pub(crate) r14: u64,
    pub(crate) r13: u64,
    pub(crate) r12: u64,
    pub(crate) rbx: u64,
    pub(crate) rbp: u64,
    pub(crate) r11: u64,
    pub(crate) r10: u64,
    pub(crate) r9: u64,
    pub(crate) r8: u64,
    pub(crate) rdi: u64,
    pub(crate) rsi: u64,
    pub(crate) rdx: u64,
    pub(crate) rcx: u64,
    pub(crate) rax: u64,
    pub(crate) rip: u64,
    pub(crate) cs: u64,
    pub(crate) rflags: u64,
    pub(crate) rsp: u64,
    pub(crate) ss: u64,
}

global_asm!(
    r#"
.extern rust_timer_handler
.global timer_stub
.global jump_to_task

# 定时器中断入口：CPU 已压入 SS/RSP/RFLAGS/CS/RIP（5 值，换特权级）。
timer_stub:
    push rax
    push rcx
    push rdx
    push rsi
    push rdi
    push r8
    push r9
    push r10
    push r11
    push rbp
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov rdi, rsp              # rdi = 保存上下文指针
    call rust_timer_handler   # rax = 下一个任务的上下文指针
    mov rsp, rax
    jmp restore_task

# 从内核主流程切入第一个任务：rdi = 合成上下文指针。
jump_to_task:
    mov rsp, rdi
    jmp restore_task

# 恢复：pop 15 个寄存器，iretq 弹 5 值（RIP/CS/RFLAGS/RSP/SS）回到用户态。
restore_task:
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    pop rbp
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rax
    iretq
"#
);

global_asm!(
    r#"
.extern rust_syscall_handler
.global syscall_stub

# 系统调用入口（int 0x80，ring 3 → ring 0）：CPU 已压入 SS/RSP/RFLAGS/CS/RIP（5 值）。
syscall_stub:
    push rax
    push rcx
    push rdx
    push rsi
    push rdi
    push r8
    push r9
    push r10
    push r11
    push rbp
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov rdi, rsp              # rdi = 保存上下文指针
    call rust_syscall_handler # rax = 修改后的上下文指针（返回值写回 rax）
    mov rsp, rax
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    pop rbp
    pop r11
    pop r10
    pop r9
    pop r8
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rax
    iretq
"#
);

unsafe extern "C" {
    fn timer_stub();
    fn jump_to_task(rsp: usize) -> !;
    fn syscall_stub();
}

const STACK_SIZE: usize = 1024 * 16; // 16 KiB 每栈

/// 任务状态：可运行 / 阻塞（receive 空时）。
#[derive(Clone, Copy, PartialEq)]
pub enum TaskState {
    Runnable,
    Blocked,
}

pub struct Task {
    #[allow(dead_code)]
    pub id: u64,
    #[allow(dead_code)]
    kernel_stack: Box<[u8]>, // ring 0 内核栈（堆上，supervisor）
    kstack_top: usize,       // TSS.RSP0 应指向这里
    rsp: usize,              // 内核 RSP（指向 Context）
    cr3: u64,                // 任务页表（PML4 物理地址）
    state: TaskState,
    blocked_on: Option<usize>, // 阻塞在哪个端点（0 表无）
}

impl Task {
    pub fn new(id: u64, entry: usize, user_stack_top: usize, cr3: u64) -> Task {
        let mut kernel_stack = vec![0u8; STACK_SIZE].into_boxed_slice();
        let kstack_top = (kernel_stack.as_ptr() as usize + kernel_stack.len()) & !0xF;
        let rsp = setup_context(&mut kernel_stack, user_stack_top, entry);
        Task {
            id,
            kernel_stack,
            kstack_top,
            rsp,
            cr3,
            state: TaskState::Runnable,
            blocked_on: None,
        }
    }
}

/// 在内核栈顶布置合成 `Context`，首次 iretq 时跳进 entry（用户态），且 RFLAGS 带 IF=1。
fn setup_context(kernel_stack: &mut [u8], user_stack_top: usize, entry: usize) -> usize {
    let kstack_top = (kernel_stack.as_ptr() as usize + kernel_stack.len()) & !0xF;
    let base = kstack_top - core::mem::size_of::<Context>(); // 160
    let ctx = base as *mut Context;
    unsafe {
        (*ctx) = Context {
            r15: 0,
            r14: 0,
            r13: 0,
            r12: 0,
            rbx: 0,
            rbp: 0,
            r11: 0,
            r10: 0,
            r9: 0,
            r8: 0,
            rdi: 0,
            rsi: 0,
            rdx: 0,
            rcx: 0,
            rax: 0,
            rip: entry as u64,
            cs: crate::gdt::USER_CS as u64,
            rflags: 0x202, // 保留位(位1) + IF(位9)
            rsp: user_stack_top as u64,
            ss: crate::gdt::USER_SS as u64,
        };
    }
    base
}

pub struct Scheduler {
    tasks: Vec<Task>,
    current: usize,
}

impl Scheduler {
    pub const fn new() -> Scheduler {
        Scheduler {
            tasks: Vec::new(),
            current: 0,
        }
    }

    pub fn spawn(&mut self, entry: usize, user_stack_top: usize, cr3: u64) {
        let id = self.tasks.len() as u64;
        self.tasks.push(Task::new(id, entry, user_stack_top, cr3));
    }
}

static mut SCHEDULER: Scheduler = Scheduler::new();

/// 派生一个任务（entry=代码虚拟地址，user_stack_top=用户栈顶，cr3=页表）
pub fn spawn(entry: usize, user_stack_top: usize, cr3: u64) {
    unsafe {
        (&mut *core::ptr::addr_of_mut!(SCHEDULER)).spawn(entry, user_stack_top, cr3);
    }
}

/// 当前运行的任务索引（供系统调用处理判定调用者身份）。
pub fn current_id() -> usize {
    unsafe { (&*core::ptr::addr_of_mut!(SCHEDULER)).current }
}

/// 从 current 起轮转找下一个可运行任务（跳过阻塞）。全部阻塞则返回 current（死锁兜底）。
fn next_runnable(current: usize) -> usize {
    unsafe {
        let s = &*core::ptr::addr_of_mut!(SCHEDULER);
        let n = s.tasks.len();
        for i in 1..=n {
            let idx = (current + i) % n;
            if s.tasks[idx].state == TaskState::Runnable {
                return idx;
            }
        }
        current
    }
}

/// 阻塞当前任务（阻塞在 endpoint 端点）：保存 ctx、标记 Blocked、切到下一个可运行任务。
/// 返回下一个任务的上下文指针（供 syscall stub 恢复）。
pub fn block_current(ctx: *mut Context, endpoint: usize) -> *mut Context {
    unsafe {
        let s = &mut *core::ptr::addr_of_mut!(SCHEDULER);
        let current = s.current;
        s.tasks[current].rsp = ctx as usize;
        s.tasks[current].state = TaskState::Blocked;
        s.tasks[current].blocked_on = Some(endpoint);
        let next = next_runnable(current);
        s.current = next;
        load_cr3(s.tasks[next].cr3);
        crate::gdt::set_rsp0(x86_64::VirtAddr::new(s.tasks[next].kstack_top as u64));
        s.tasks[next].rsp as *mut Context
    }
}

/// 加载任务的页表（CR3）。
unsafe fn load_cr3(cr3: u64) {
    unsafe {
        x86_64::registers::control::Cr3::write(
            PhysFrame::containing_address(PhysAddr::new(cr3)),
            x86_64::registers::control::Cr3Flags::empty(),
        );
    }
}

/// 唤醒阻塞在 endpoint 端点上的所有任务（标记 Runnable）。
pub fn wake(endpoint: usize) {
    unsafe {
        let s = &mut *core::ptr::addr_of_mut!(SCHEDULER);
        for t in s.tasks.iter_mut() {
            if t.state == TaskState::Blocked && t.blocked_on == Some(endpoint) {
                t.state = TaskState::Runnable;
                t.blocked_on = None;
            }
        }
    }
}

/// 从内核主流程切到第一个任务（不再返回）
pub fn run() -> ! {
    let (first_rsp, first_kstack_top, first_cr3) = unsafe {
        let s = &mut *core::ptr::addr_of_mut!(SCHEDULER);
        if s.tasks.is_empty() {
            loop {}
        }
        (s.tasks[0].rsp, s.tasks[0].kstack_top, s.tasks[0].cr3)
    };
    // 加载第一个任务的页表 + 设置 TSS.RSP0，随后 iretq 切到 ring 3
    unsafe {
        load_cr3(first_cr3);
    }
    crate::gdt::set_rsp0(x86_64::VirtAddr::new(first_kstack_top as u64));
    unsafe {
        jump_to_task(first_rsp);
    }
}

/// 定时器中断的 Rust 处理入口：EOI + 计数 + 轮转，返回下一个任务的上下文指针。
#[unsafe(no_mangle)]
extern "C" fn rust_timer_handler(ctx: *mut Context) -> *mut Context {
    // EOI
    unsafe {
        let mut eoi: x86_64::instructions::port::Port<u8> =
            x86_64::instructions::port::Port::new(0x20);
        eoi.write(0x20);
    }
    let ticks = crate::interrupts::TICKS.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1;

    unsafe {
        let s = &mut *core::ptr::addr_of_mut!(SCHEDULER);
        if s.tasks.len() < 2 {
            return ctx;
        }
        let current = s.current;
        s.tasks[current].rsp = ctx as usize;
        // 找下一个可运行任务（跳过阻塞）
        let n = s.tasks.len();
        let mut next = current;
        for i in 1..=n {
            let idx = (current + i) % n;
            if s.tasks[idx].state == TaskState::Runnable {
                next = idx;
                break;
            }
        }
        s.current = next;
        let next_rsp = s.tasks[next].rsp;
        // 加载下一个任务的页表 + 更新 TSS.RSP0
        load_cr3(s.tasks[next].cr3);
        crate::gdt::set_rsp0(x86_64::VirtAddr::new(s.tasks[next].kstack_top as u64));
        // 节流打印切换（每 100 tick 一次，约 1 秒）
        if ticks % 100 == 0 {
            crate::println!("[sched] tick={} {} -> {}", ticks, s.tasks[current].id, s.tasks[next].id);
        }
        next_rsp as *mut Context
    }
}

/// 返回定时器中断 stub 的地址，供 IDT 登记。
pub fn timer_stub_addr() -> u64 {
    timer_stub as *const () as usize as u64
}

/// 返回系统调用 stub 的地址，供 IDT 登记。
pub fn syscall_stub_addr() -> u64 {
    syscall_stub as *const () as usize as u64
}

//! 能力 + IPC + 预算 + 审计 + 快照：把纯状态机 `state::KernelState` 包成内核全局。
//!
//! 不变量逻辑都在 `state` crate（无副作用、无 unsafe），这里只做 static mut 包装，
//! 并在 `send` 成功时唤醒阻塞在该端点的任务（内核侧副作用）。

use core::ptr::addr_of_mut;
use state::KernelState;

static mut KERNEL_STATE: KernelState = KernelState::new();

pub use state::Recv;

pub fn create_endpoint(task: usize) -> u64 {
    unsafe { (&mut *addr_of_mut!(KERNEL_STATE)).create_endpoint(task) }
}

pub fn grant(task: usize, dst: usize, cap_id: u64) -> bool {
    unsafe { (&mut *addr_of_mut!(KERNEL_STATE)).grant(task, dst, cap_id) }
}

pub fn copy(task: usize, dst: usize, cap_id: u64) -> bool {
    unsafe { (&mut *addr_of_mut!(KERNEL_STATE)).copy(task, dst, cap_id) }
}

pub fn revoke(target: usize, cap_id: u64) -> bool {
    unsafe { (&mut *addr_of_mut!(KERNEL_STATE)).revoke(target, cap_id) }
}

pub fn send(task: usize, cap_id: u64, msg: u64) -> bool {
    unsafe {
        match (&mut *addr_of_mut!(KERNEL_STATE)).send(task, cap_id, msg) {
            Some(ep) => {
                crate::task::wake(ep); // 唤醒阻塞在此端点的接收者
                true
            }
            None => false,
        }
    }
}

pub fn receive(task: usize, cap_id: u64) -> Recv {
    unsafe { (&mut *addr_of_mut!(KERNEL_STATE)).receive(task, cap_id) }
}

pub fn get_budget(task: usize) -> u64 {
    unsafe { (&*addr_of_mut!(KERNEL_STATE)).get_budget(task) }
}

pub fn audit_count() -> usize {
    unsafe { (&*addr_of_mut!(KERNEL_STATE)).audit_count() }
}

pub fn audit_read(index: usize) -> Option<(u64, u64, u64)> {
    unsafe { (&*addr_of_mut!(KERNEL_STATE)).audit_read(index) }
}

pub fn snapshot(task: usize) -> bool {
    unsafe { (&mut *addr_of_mut!(KERNEL_STATE)).snapshot(task) }
}

pub fn restore(task: usize) -> bool {
    unsafe { (&mut *addr_of_mut!(KERNEL_STATE)).restore(task) }
}

pub fn check_invariants() -> bool {
    unsafe { (&*addr_of_mut!(KERNEL_STATE)).check_invariants() }
}

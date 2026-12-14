//! 内核（Stage 3 微内核原语）的集成测试。
//!
//! 这些测试在本 crate 之外运行，因此**无法**构造 `Cap`（字段私有）——
//! 这正是「能力不可伪造」的类型层体现：测试只能通过 `sys_grant` 拿到
//! 能力 token，然后用它去 `sys_invoke`。

use agent_kernel::kernel::{Kernel, KernelError};

/// 对应 Lean 的 grant_adds_cap / revoke_removes_cap / invoke_none_after_revoke
#[test]
fn capability_roundtrip() {
    let mut k = Kernel::boot(100);
    let a0 = k.sys_spawn(40).unwrap();
    let cap = k.sys_grant(a0, "LeanCheck").unwrap();
    assert_eq!(cap.tool(), "LeanCheck");
    assert_eq!(k.cap_count_of(a0), Some(1));
    assert!(k.has_cap(a0, &cap));

    // invoke 成功
    assert!(k.sys_invoke(a0, &cap).is_ok());

    // revoke 移除
    assert!(k.sys_revoke(a0, &cap).is_ok());
    assert!(!k.has_cap(a0, &cap));

    // 撤销后调用必被拒
    assert_eq!(k.sys_invoke(a0, &cap), Err(KernelError::CapNotHeld));
    assert!(k.check_invariants());
}

/// 跨 agent 隔离：A 的能力 B 用不了
#[test]
fn cross_agent_isolation() {
    let mut k = Kernel::boot(100);
    let a0 = k.sys_spawn(40).unwrap();
    let a1 = k.sys_spawn(20).unwrap();
    let cap = k.sys_grant(a0, "LeanCheck").unwrap();

    assert!(k.sys_invoke(a0, &cap).is_ok());
    assert_eq!(k.sys_invoke(a1, &cap), Err(KernelError::CapNotHeld));
    assert_eq!(k.sys_revoke(a1, &cap), Err(KernelError::CapNotHeld));
    // a1 撤销失败，a0 仍持有
    assert!(k.has_cap(a0, &cap));
}

/// 不变量在一连串 syscall 后保持（对应 Lean 的 *_preserves_*）
#[test]
fn invariants_through_sequence() {
    let mut k = Kernel::boot(100);
    assert!(k.check_invariants());

    let a0 = k.sys_spawn(40).unwrap();
    assert!(k.check_invariants());

    let cap = k.sys_grant(a0, "LeanCheck").unwrap();
    assert!(k.check_invariants());

    k.sys_invoke(a0, &cap).unwrap();
    assert!(k.check_invariants());

    k.sys_spend(a0, 5).unwrap();
    assert!(k.check_invariants());
    assert_eq!(k.budget_of(a0), Some(35));

    k.sys_page_in(a0, 42).unwrap();
    assert!(k.check_invariants());
    assert!(k.pager_has(a0, 42));

    k.sys_page_out(a0, 42).unwrap();
    assert!(k.check_invariants());
    assert!(!k.pager_has(a0, 42));
}

/// 预算不足 / agent 不存在被拒，且状态不变
#[test]
fn errors_rejected() {
    let mut k = Kernel::boot(100);
    let a0 = k.sys_spawn(10).unwrap();

    assert_eq!(k.sys_spend(a0, 11), Err(KernelError::InsufficientBudget));
    assert_eq!(k.sys_spend(99, 1), Err(KernelError::AgentNotFound));
    assert_eq!(
        k.sys_grant(99, "X").err(),
        Some(KernelError::AgentNotFound)
    );
    assert!(k.check_invariants());
    assert_eq!(k.budget_of(a0), Some(10));
}

/// 审计 append-only：每次成功 syscall 后 log 只增
#[test]
fn audit_grows() {
    let mut k = Kernel::boot(100);
    let mut prev = k.audit_len();
    let a0 = k.sys_spawn(40).unwrap();
    assert!(k.audit_len() > prev);
    prev = k.audit_len();
    let cap = k.sys_grant(a0, "X").unwrap();
    assert!(k.audit_len() > prev);
    prev = k.audit_len();
    k.sys_invoke(a0, &cap).unwrap();
    assert!(k.audit_len() > prev);
}

/// 换页跨 agent 隔离（对应 pageOut_leaves_other）
#[test]
fn pager_cross_agent_isolation() {
    let mut k = Kernel::boot(100);
    let a0 = k.sys_spawn(40).unwrap();
    let a1 = k.sys_spawn(20).unwrap();

    k.sys_page_in(a0, 42).unwrap();
    // a1 换出 a0 的页，不动它
    k.sys_page_out(a1, 42).unwrap();
    assert!(k.pager_has(a0, 42));
    // a0 自己换出，才移除
    k.sys_page_out(a0, 42).unwrap();
    assert!(!k.pager_has(a0, 42));
    assert!(k.check_invariants());
}

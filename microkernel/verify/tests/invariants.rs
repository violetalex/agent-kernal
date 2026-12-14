//! Property test：随机操作序列下，内核三不变量恒成立。
//!
//! 对应 Lean 的三个定理：
//!   - 预算守恒：sum(budgets) + spent == 初始总量
//!   - 能力守恒：total_caps == 各任务能力数之和
//!   - 审计 append-only：重算校验和 == 存储校验和

use proptest::prelude::*;
use state::KernelState;

/// 一个可执行的操作。
#[derive(Debug, Clone, Copy)]
enum Op {
    Create(usize),
    Grant(usize, usize, u64),
    Copy(usize, usize, u64),
    Revoke(usize, u64),
    Send(usize, u64, u64),
    Receive(usize, u64),
    Snapshot(usize),
    Restore(usize),
}

fn apply(s: &mut KernelState, op: Op) {
    match op {
        Op::Create(t) => {
            s.create_endpoint(t);
        }
        Op::Grant(t, d, c) => {
            s.grant(t, d, c);
        }
        Op::Copy(t, d, c) => {
            s.copy(t, d, c);
        }
        Op::Revoke(t, c) => {
            s.revoke(t, c);
        }
        Op::Send(t, c, m) => {
            s.send(t, c, m);
        }
        Op::Receive(t, c) => {
            s.receive(t, c);
        }
        Op::Snapshot(t) => {
            s.snapshot(t);
        }
        Op::Restore(t) => {
            s.restore(t);
        }
    }
}

fn arb_op() -> impl Strategy<Value = Op> {
    let task = 0..state::MAX_TASKS;
    let cap = 0..state::MAX_ENDPOINTS as u64;
    prop_oneof![
        task.clone().prop_map(Op::Create),
        (task.clone(), task.clone(), cap.clone()).prop_map(|(t, d, c)| Op::Grant(t, d, c)),
        (task.clone(), task.clone(), cap.clone()).prop_map(|(t, d, c)| Op::Copy(t, d, c)),
        (task.clone(), cap.clone()).prop_map(|(t, c)| Op::Revoke(t, c)),
        (task.clone(), cap.clone(), any::<u64>()).prop_map(|(t, c, m)| Op::Send(t, c, m)),
        (task.clone(), cap.clone()).prop_map(|(t, c)| Op::Receive(t, c)),
        task.clone().prop_map(Op::Snapshot),
        task.clone().prop_map(Op::Restore),
    ]
}

proptest! {
    /// 随机操作序列下，三不变量恒成立。
    #[test]
    fn invariants_hold_under_random_ops(ops in prop::collection::vec(arb_op(), 0..300)) {
        let mut s = KernelState::new();
        prop_assert!(s.check_invariants(), "初始不变量应成立");
        for op in ops {
            apply(&mut s, op);
            prop_assert!(s.check_invariants(), "操作 {:?} 后不变量被破坏", op);
        }
    }
}

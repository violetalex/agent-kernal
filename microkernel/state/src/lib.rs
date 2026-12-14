//! 内核不变量逻辑的纯状态机（无副作用、无静态全局、无 unsafe）。
//!
//! 这是 Lean 三不变量（预算守恒/能力守恒/审计 append-only）在 Rust 的忠实实例化。
//! 真内核 `cap.rs` 把这个 `KernelState` 包成 `static mut`，`verify` crate 则直接对它做 property test。

#![no_std]

pub const MAX_ENDPOINTS: usize = 8;
pub const MAX_TASKS: usize = 8;
pub const MAX_CAPS_PER_TASK: usize = 8;
pub const MAX_AUDIT: usize = 64;
pub const ENDPOINT_CAPACITY: usize = 8;
pub const INITIAL_BUDGET: u64 = 8;

/// 端点：固定大小环形消息队列。
#[derive(Clone, Copy)]
struct Endpoint {
    buf: [u64; ENDPOINT_CAPACITY],
    head: usize,
    count: usize,
}

impl Endpoint {
    const fn new() -> Endpoint {
        Endpoint {
            buf: [0; ENDPOINT_CAPACITY],
            head: 0,
            count: 0,
        }
    }

    fn send(&mut self, msg: u64) -> bool {
        if self.count >= ENDPOINT_CAPACITY {
            return false;
        }
        let idx = (self.head + self.count) % ENDPOINT_CAPACITY;
        self.buf[idx] = msg;
        self.count += 1;
        true
    }

    fn recv(&mut self) -> Option<u64> {
        if self.count == 0 {
            return None;
        }
        let msg = self.buf[self.head];
        self.head = (self.head + 1) % ENDPOINT_CAPACITY;
        self.count -= 1;
        Some(msg)
    }
}

/// 每任务能力集（固定大小，无堆）。
#[derive(Clone, Copy)]
struct CapSet {
    ids: [u64; MAX_CAPS_PER_TASK],
    count: usize,
}

impl CapSet {
    const fn new() -> CapSet {
        CapSet {
            ids: [0; MAX_CAPS_PER_TASK],
            count: 0,
        }
    }

    fn contains(&self, id: u64) -> bool {
        self.ids[..self.count].contains(&id)
    }

    fn add(&mut self, id: u64) -> bool {
        if self.count >= MAX_CAPS_PER_TASK || self.contains(id) {
            return false;
        }
        self.ids[self.count] = id;
        self.count += 1;
        true
    }

    fn remove(&mut self, id: u64) -> bool {
        for i in 0..self.count {
            if self.ids[i] == id {
                self.ids[i] = self.ids[self.count - 1];
                self.count -= 1;
                return true;
            }
        }
        false
    }

    fn len(&self) -> usize {
        self.count
    }
}

/// 快照：预算 + 能力集检查点。
#[derive(Clone, Copy)]
struct Snapshot {
    budget: u64,
    caps: CapSet,
}

/// 审计条目。
#[derive(Clone, Copy)]
struct AuditEntry {
    op: u64,
    task: u64,
    arg: u64,
}

impl AuditEntry {
    const fn new() -> AuditEntry {
        AuditEntry {
            op: 0,
            task: 0,
            arg: 0,
        }
    }
}

/// 接收结果。
pub enum Recv {
    Msg(u64),
    Empty(usize),
    NoCap,
}

/// 内核状态机：能力 + 端点 + 预算 + 审计 + 快照。
pub struct KernelState {
    endpoints: [Endpoint; MAX_ENDPOINTS],
    cap_to_endpoint: [i64; MAX_ENDPOINTS], // cap id → 端点索引（-1=无效）
    task_caps: [CapSet; MAX_TASKS],
    next_endpoint: usize,
    next_cap_id: u64,
    total_caps: usize,
    budgets: [u64; MAX_TASKS],
    spent: u64,
    audit: [AuditEntry; MAX_AUDIT],
    audit_count: usize,
    audit_checksum: u64,
    snapshots: [Option<Snapshot>; MAX_TASKS],
}

impl KernelState {
    pub const fn new() -> KernelState {
        KernelState {
            endpoints: [Endpoint::new(); MAX_ENDPOINTS],
            cap_to_endpoint: [-1; MAX_ENDPOINTS],
            task_caps: [CapSet::new(); MAX_TASKS],
            next_endpoint: 0,
            next_cap_id: 0,
            total_caps: 0,
            budgets: [INITIAL_BUDGET; MAX_TASKS],
            spent: 0,
            audit: [AuditEntry::new(); MAX_AUDIT],
            audit_count: 0,
            audit_checksum: 0,
            snapshots: [None; MAX_TASKS],
        }
    }

    fn audit_append(&mut self, op: u64, task: u64, arg: u64) {
        if self.audit_count < MAX_AUDIT {
            self.audit[self.audit_count] = AuditEntry { op, task, arg };
            self.audit_count += 1;
            self.audit_checksum = self
                .audit_checksum
                .wrapping_add(op)
                .wrapping_add(task)
                .wrapping_add(arg);
        }
    }

    fn recompute_checksum(&self) -> u64 {
        let mut h = 0u64;
        for i in 0..self.audit_count {
            let e = &self.audit[i];
            h = h.wrapping_add(e.op).wrapping_add(e.task).wrapping_add(e.arg);
        }
        h
    }

    fn charge(&mut self, task: usize, amount: u64) -> bool {
        if self.budgets[task] < amount {
            return false;
        }
        self.budgets[task] -= amount;
        self.spent += amount;
        true
    }

    /// 创建端点并把能力授予 task，返回 cap id（失败返回 u64::MAX）。
    pub fn create_endpoint(&mut self, task: usize) -> u64 {
        let next_ep = self.next_endpoint;
        if next_ep >= MAX_ENDPOINTS {
            return u64::MAX;
        }
        let cap_id = self.next_cap_id;
        self.next_cap_id += 1;
        self.next_endpoint += 1;
        self.endpoints[next_ep] = Endpoint::new();
        self.cap_to_endpoint[cap_id as usize] = next_ep as i64;
        if !self.task_caps[task].add(cap_id) {
            return u64::MAX;
        }
        self.total_caps += 1;
        self.audit_append(2, task as u64, cap_id);
        cap_id
    }

    /// 把能力 cap_id 转移给 dst（源失去、目标获得，总数守恒）。
    pub fn grant(&mut self, task: usize, dst: usize, cap_id: u64) -> bool {
        if dst >= MAX_TASKS {
            return false;
        }
        if !self.task_caps[task].contains(cap_id) {
            return false;
        }
        self.task_caps[task].remove(cap_id);
        let ok = self.task_caps[dst].add(cap_id);
        if ok {
            self.audit_append(5, task as u64, cap_id);
        } else {
            self.task_caps[task].add(cap_id); // 回滚
        }
        ok
    }

    /// 把能力 cap_id 复制给 dst（源保留、目标也获得，总数 +1）。
    pub fn copy(&mut self, task: usize, dst: usize, cap_id: u64) -> bool {
        if dst >= MAX_TASKS {
            return false;
        }
        if !self.task_caps[task].contains(cap_id) {
            return false;
        }
        let ok = self.task_caps[dst].add(cap_id);
        if ok {
            self.total_caps += 1;
            self.audit_append(9, task as u64, cap_id);
        }
        ok
    }

    /// 撤销 target 持有的能力 cap_id（总数 -1，不动预算）。
    pub fn revoke(&mut self, target: usize, cap_id: u64) -> bool {
        if target >= MAX_TASKS {
            return false;
        }
        let ok = self.task_caps[target].remove(cap_id);
        if ok {
            self.total_caps -= 1;
            self.audit_append(10, target as u64, cap_id);
        }
        ok
    }

    /// 发送消息到 cap_id 引用的端点（需持有能力，扣 1 预算）。成功返回端点索引。
    pub fn send(&mut self, task: usize, cap_id: u64, msg: u64) -> Option<usize> {
        if !self.task_caps[task].contains(cap_id) {
            return None;
        }
        let ep = self.cap_to_endpoint[cap_id as usize];
        if ep < 0 {
            return None;
        }
        if !self.charge(task, 1) {
            return None;
        }
        let ok = self.endpoints[ep as usize].send(msg);
        if ok {
            self.audit_append(3, task as u64, msg);
            Some(ep as usize)
        } else {
            None
        }
    }

    /// 从 cap_id 引用的端点接收消息（非阻塞；空则 Empty(ep)）。
    pub fn receive(&mut self, task: usize, cap_id: u64) -> Recv {
        if !self.task_caps[task].contains(cap_id) {
            return Recv::NoCap;
        }
        let ep = self.cap_to_endpoint[cap_id as usize];
        if ep < 0 {
            return Recv::NoCap;
        }
        match self.endpoints[ep as usize].recv() {
            Some(m) => {
                self.audit_append(4, task as u64, m);
                Recv::Msg(m)
            }
            None => Recv::Empty(ep as usize),
        }
    }

    /// 返回 task 的剩余预算。
    pub fn get_budget(&self, task: usize) -> u64 {
        self.budgets[task]
    }

    /// 返回审计日志条数。
    pub fn audit_count(&self) -> usize {
        self.audit_count
    }

    /// 读审计条目。
    pub fn audit_read(&self, index: usize) -> Option<(u64, u64, u64)> {
        if index >= self.audit_count {
            return None;
        }
        let e = &self.audit[index];
        Some((e.op, e.task, e.arg))
    }

    /// 捕获 task 当前的预算 + 能力集到快照槽。
    pub fn snapshot(&mut self, task: usize) -> bool {
        let budget = self.budgets[task];
        let caps = self.task_caps[task];
        self.snapshots[task] = Some(Snapshot { budget, caps });
        self.audit_append(12, task as u64, budget);
        true
    }

    /// 回滚 task 的预算 + 能力集到快照，并调整 SPENT/TOTAL_CAPS 维持守恒。
    pub fn restore(&mut self, task: usize) -> bool {
        let snap = match self.snapshots[task] {
            Some(s) => s,
            None => return false,
        };
        let cur_budget = self.budgets[task];
        let spent_since = snap.budget.wrapping_sub(cur_budget);
        self.spent = self.spent.wrapping_sub(spent_since);
        self.budgets[task] = snap.budget;
        let cur_caps = self.task_caps[task];
        self.total_caps = self
            .total_caps
            .wrapping_add(snap.caps.len())
            .wrapping_sub(cur_caps.len());
        self.task_caps[task] = snap.caps;
        self.audit_append(13, task as u64, snap.budget);
        true
    }

    /// 校验三不变量：预算守恒 + 能力守恒 + 审计 append-only（校验和）。
    pub fn check_invariants(&self) -> bool {
        let mut budget_sum = 0u64;
        for b in self.budgets.iter() {
            budget_sum += *b;
        }
        let budget_ok = budget_sum + self.spent == INITIAL_BUDGET * MAX_TASKS as u64;

        let mut cap_sum = 0usize;
        for c in self.task_caps.iter() {
            cap_sum += c.len();
        }
        let cap_ok = cap_sum == self.total_caps;

        let audit_ok = self.recompute_checksum() == self.audit_checksum;

        budget_ok && cap_ok && audit_ok
    }
}

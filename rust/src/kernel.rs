//! Stage 3：微内核原语——seL4 能力脊柱 + syscall 面
//!
//! 相对 `spec`（函数式语义模型，忠实于 Lean 规范）的精化，三处关键差别：
//!
//! 1. **状态私有**：`Kernel` 独占 `State`，外部只能通过 syscall 触碰，
//!    对应「内核是唯一受信边界」。
//! 2. **能力不可伪造**：`Cap` 字段私有、`id` 由内核单调颁发；本 crate
//!    之外无法构造或改写一个 `Cap`，对应 seL4 的「能力是不可伪造的对象引用」。
//! 3. **能力注册表**：内核记录已颁发的 `id`（`issued`），`sys_invoke`
//!    校验「已颁发 + 当前持有」，对应 seL4 的 CSpace。

use std::collections::HashSet;

use crate::{Budget, ContextPager, Page};

/// 不可伪造的能力 token（seL4 能力脊柱）。
///
/// 字段私有：`kernel` 模块之外（含集成测试）无法构造 `Cap`，只能通过
/// `Kernel::sys_grant` 获得。这是类型层的不可伪造性，比语义层的
/// 「只经 grant 进入能力集」更强。
#[derive(Clone, Debug)]
pub struct Cap {
    id: u64,
    tool: String,
}

impl Cap {
    /// 该能力授权的工具（只读）
    pub fn tool(&self) -> &str {
        &self.tool
    }
}

/// 内核错误
#[derive(Debug, PartialEq, Eq)]
pub enum KernelError {
    AgentNotFound,
    InsufficientBudget,
    CapNotHeld,
}

/// 内核审计事件（能力事件记 tool 字符串，`Cap` 本体不可外泄）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Audit {
    Spawn(u64),
    Grant(u64, String),
    Revoke(u64, String),
    Invoke(u64, String),
    Spend(u64, Budget),
    PageIn(u64, u64),
    PageOut(u64, u64),
}

/// 内核持有的 agent（caps/budget 私有，只有内核能改）
struct Agent {
    id: u64,
    caps: Vec<Cap>,
    budget: Budget,
}

/// 内核状态（私有）
struct State {
    agents: Vec<Agent>,
    free_pool: Budget,
    spent: Budget,
    total: Budget,
    log: Vec<Audit>,
    next_id: u64,
    pager: ContextPager,
}

/// 内核：独占状态，只暴露 syscall
pub struct Kernel {
    state: State,
    next_cap_id: u64,
    issued: HashSet<u64>,
}

impl Kernel {
    /// 引导：以 total 预算创建空内核
    pub fn boot(total: Budget) -> Kernel {
        Kernel {
            state: State {
                agents: vec![],
                free_pool: total,
                spent: 0,
                total,
                log: vec![],
                next_id: 0,
                pager: ContextPager { resident: vec![] },
            },
            next_cap_id: 0,
            issued: HashSet::new(),
        }
    }

    /// syscall：spawn（新建 agent，返回其 id）
    pub fn sys_spawn(&mut self, budget: Budget) -> Result<u64, KernelError> {
        if budget > self.state.free_pool {
            return Err(KernelError::InsufficientBudget);
        }
        let id = self.state.next_id;
        self.state.agents.push(Agent {
            id,
            caps: vec![],
            budget,
        });
        self.state.free_pool -= budget;
        self.state.next_id += 1;
        self.state.log.push(Audit::Spawn(id));
        Ok(id)
    }

    /// syscall：grant（内核 mint 一个能力并授予某 agent，返回 token）
    pub fn sys_grant(&mut self, aid: u64, tool: &str) -> Result<Cap, KernelError> {
        // 内核 mint：单调颁发唯一 id，记入注册表
        let cap_id = self.next_cap_id;
        self.next_cap_id += 1;
        self.issued.insert(cap_id);
        let cap = Cap {
            id: cap_id,
            tool: tool.to_string(),
        };
        {
            let a = self
                .state
                .agents
                .iter_mut()
                .find(|a| a.id == aid)
                .ok_or(KernelError::AgentNotFound)?;
            a.caps.push(cap.clone());
        }
        self.state.log.push(Audit::Grant(aid, tool.to_string()));
        Ok(cap)
    }

    /// syscall：revoke（移除某 agent 持有的能力）
    pub fn sys_revoke(&mut self, aid: u64, cap: &Cap) -> Result<(), KernelError> {
        {
            let a = self
                .state
                .agents
                .iter_mut()
                .find(|a| a.id == aid)
                .ok_or(KernelError::AgentNotFound)?;
            let before = a.caps.len();
            a.caps.retain(|c| c.id != cap.id);
            if a.caps.len() == before {
                return Err(KernelError::CapNotHeld);
            }
        }
        self.state.log.push(Audit::Revoke(aid, cap.tool.clone()));
        Ok(())
    }

    /// syscall：invoke（校验：能力已颁发 + 该 agent 当前持有）
    pub fn sys_invoke(&mut self, aid: u64, cap: &Cap) -> Result<(), KernelError> {
        // 防御纵深：即使 token 以某种方式被伪造/重放，也必须已颁发
        if !self.issued.contains(&cap.id) {
            return Err(KernelError::CapNotHeld);
        }
        {
            let a = self
                .state
                .agents
                .iter()
                .find(|a| a.id == aid)
                .ok_or(KernelError::AgentNotFound)?;
            if !a.caps.iter().any(|c| c.id == cap.id) {
                return Err(KernelError::CapNotHeld);
            }
        }
        self.state.log.push(Audit::Invoke(aid, cap.tool.clone()));
        Ok(())
    }

    /// syscall：spend（预算不足则拒绝）
    pub fn sys_spend(&mut self, aid: u64, n: Budget) -> Result<(), KernelError> {
        {
            let a = self
                .state
                .agents
                .iter_mut()
                .find(|a| a.id == aid)
                .ok_or(KernelError::AgentNotFound)?;
            if n > a.budget {
                return Err(KernelError::InsufficientBudget);
            }
            a.budget -= n;
        }
        self.state.spent += n;
        self.state.log.push(Audit::Spend(aid, n));
        Ok(())
    }

    /// syscall：page_in（装入页面，agent 必须存在）
    pub fn sys_page_in(&mut self, aid: u64, key: u64) -> Result<(), KernelError> {
        if !self.state.agents.iter().any(|a| a.id == aid) {
            return Err(KernelError::AgentNotFound);
        }
        self.state.pager.resident.insert(0, (aid, Page { key }));
        self.state.log.push(Audit::PageIn(aid, key));
        Ok(())
    }

    /// syscall：page_out（显式换出，只移除 (aid, key) 这一项）
    pub fn sys_page_out(&mut self, aid: u64, key: u64) -> Result<(), KernelError> {
        let p = Page { key };
        self.state
            .pager
            .resident
            .retain(|(a, pg)| !(*a == aid && pg == &p));
        self.state.log.push(Audit::PageOut(aid, key));
        Ok(())
    }

    // ---------- 只读查询（供审计/测试） ----------

    pub fn agent_count(&self) -> usize {
        self.state.agents.len()
    }

    pub fn budget_of(&self, aid: u64) -> Option<Budget> {
        self.state.agents.iter().find(|a| a.id == aid).map(|a| a.budget)
    }

    pub fn cap_count_of(&self, aid: u64) -> Option<usize> {
        self.state.agents.iter().find(|a| a.id == aid).map(|a| a.caps.len())
    }

    pub fn has_cap(&self, aid: u64, cap: &Cap) -> bool {
        self.state
            .agents
            .iter()
            .find(|a| a.id == aid)
            .map(|a| a.caps.iter().any(|c| c.id == cap.id))
            .unwrap_or(false)
    }

    pub fn pager_has(&self, aid: u64, key: u64) -> bool {
        self.state
            .pager
            .resident
            .iter()
            .any(|(a, pg)| *a == aid && pg.key == key)
    }

    pub fn audit_len(&self) -> usize {
        self.state.log.len()
    }

    // ---------- 不变量 ----------

    /// 全部不变量联合检查（对应 Lean 的三条不变量 + pager 不变量）
    pub fn check_invariants(&self) -> bool {
        self.inv_budget() && self.nodup_ids() && self.all_ids_lt() && self.inv_pager()
    }

    fn inv_budget(&self) -> bool {
        let sum: Budget = self.state.agents.iter().map(|a| a.budget).sum();
        self.state.free_pool + sum + self.state.spent == self.state.total
    }

    fn nodup_ids(&self) -> bool {
        let mut seen = HashSet::new();
        self.state.agents.iter().all(|a| seen.insert(a.id))
    }

    fn all_ids_lt(&self) -> bool {
        self.state.agents.iter().all(|a| a.id < self.state.next_id)
    }

    fn inv_pager(&self) -> bool {
        self.state
            .pager
            .resident
            .iter()
            .all(|(aid, _)| self.state.agents.iter().any(|a| a.id == *aid))
    }
}

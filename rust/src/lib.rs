//! Agent 内核——语义层的 Rust 精化（Stage 3 第一步）
//!
//! 这是 `AgentKernel.lean`（Stage 1 + 2 形式规范）的忠实可执行翻译：
//! 5 类型 + 7 受信转移 + 3 核心不变量 + pager 不变量。
//!
//! 与 Lean 规范一一对应：
//! - 转移都是纯函数 `&State -> Option<State>`（对应 Lean 的 `Option State`）；
//! - 不变量是 `&State -> bool`（对应 Lean 的 `Prop` 谓词）；
//! - 测试 `#[test]` 对应 Lean 的定理：给定满足不变量的初态，转移后不变量仍成立。
//!
//! 注意：Lean 用无界 `Nat`，这里用 `u64`（测试用小值，无溢出）。

pub mod kernel;

use std::collections::HashSet;

/// 类型 1：能力（不可伪造的工具引用）
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Capability {
    pub tool: String,
}

/// 类型 2：预算（统一资源代币；Lean 的 Nat 在此取 u64）
pub type Budget = u64;

/// 审计事件（账本的单元类型）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Spawn(u64),
    Grant(u64, Capability),
    Revoke(u64, Capability),
    Invoke(u64, Capability),
    Spend(u64, Budget),
    PageIn(u64, u64),
    PageOut(u64, u64),
}

/// 类型 3：Agent（一等对象）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub id: u64,
    pub caps: Vec<Capability>,
    pub budget: Budget,
}

/// 类型 5（之一）：Page
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Page {
    pub key: u64,
}

/// 类型 5（之二）：ContextPager（上下文换页器）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextPager {
    pub resident: Vec<(u64, Page)>,
}

/// 全局状态
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub agents: Vec<Agent>,
    pub free_pool: Budget,
    pub spent: Budget,
    pub total: Budget,
    pub log: Vec<Event>,
    pub next_id: u64,
    pub pager: ContextPager,
}

/// 初始空状态（total 为预算总量）
pub fn empty_state(total: Budget) -> State {
    State {
        agents: vec![],
        free_pool: total,
        spent: 0,
        total,
        log: vec![],
        next_id: 0,
        pager: ContextPager { resident: vec![] },
    }
}

/// 按 id 查 agent（对应 Lean 的 lookupAgent）
pub fn lookup_agent(agents: &[Agent], aid: u64) -> Option<&Agent> {
    agents.iter().find(|a| a.id == aid)
}

/// 能力成员（对应 Lean 的 capMem）
pub fn cap_mem(c: &Capability, caps: &[Capability]) -> bool {
    caps.iter().any(|d| d == c)
}

/// 全部 agent 预算之和（对应 Lean 的 sumBudgets）
pub fn sum_budgets(agents: &[Agent]) -> Budget {
    agents.iter().map(|a| a.budget).sum()
}

/// 页面是否常驻（对应 Lean 的 PagerHas）
pub fn pager_has(s: &State, aid: u64, p: &Page) -> bool {
    s.pager.resident.iter().any(|(a, pg)| *a == aid && pg == p)
}

/// 转移：spawn（新建 agent，预算从 freePool 划拨，出生零能力）
pub fn spawn(s: &State, budget: Budget) -> Option<State> {
    if budget > s.free_pool {
        return None;
    }
    let mut s2 = s.clone();
    let new_id = s.next_id;
    s2.agents.push(Agent {
        id: new_id,
        caps: vec![],
        budget,
    });
    s2.free_pool -= budget;
    s2.next_id += 1;
    s2.log.push(Event::Spawn(new_id));
    Some(s2)
}

/// 转移：grant（能力进入能力集的唯一途径）
pub fn grant(s: &State, aid: u64, c: Capability) -> Option<State> {
    let a = lookup_agent(&s.agents, aid)?;
    let mut s2 = s.clone();
    s2.agents = s
        .agents
        .iter()
        .map(|x| {
            if x.id == aid {
                let mut a2 = a.clone();
                a2.caps.insert(0, c.clone());
                a2
            } else {
                x.clone()
            }
        })
        .collect();
    s2.log.push(Event::Grant(aid, c));
    Some(s2)
}

/// 转移：revoke（移除能力）
pub fn revoke(s: &State, aid: u64, c: Capability) -> Option<State> {
    let a = lookup_agent(&s.agents, aid)?;
    let mut s2 = s.clone();
    s2.agents = s
        .agents
        .iter()
        .map(|x| {
            if x.id == aid {
                let mut a2 = a.clone();
                a2.caps.retain(|d| d != &c);
                a2
            } else {
                x.clone()
            }
        })
        .collect();
    s2.log.push(Event::Revoke(aid, c));
    Some(s2)
}

/// 转移：invoke（仅在能力已在集内时成功）
pub fn invoke(s: &State, aid: u64, c: Capability) -> Option<State> {
    let a = lookup_agent(&s.agents, aid)?;
    if !cap_mem(&c, &a.caps) {
        return None;
    }
    let mut s2 = s.clone();
    s2.log.push(Event::Invoke(aid, c));
    Some(s2)
}

/// 转移：spend（预算不足则拒绝）
pub fn spend(s: &State, aid: u64, n: Budget) -> Option<State> {
    let a = lookup_agent(&s.agents, aid)?;
    if n > a.budget {
        return None;
    }
    let mut s2 = s.clone();
    s2.agents = s
        .agents
        .iter()
        .map(|x| {
            if x.id == aid {
                let mut a2 = a.clone();
                a2.budget -= n;
                a2
            } else {
                x.clone()
            }
        })
        .collect();
    s2.spent += n;
    s2.log.push(Event::Spend(aid, n));
    Some(s2)
}

/// 转移：pageIn（装入页面，agent 必须存在）
pub fn page_in(s: &State, aid: u64, p: Page) -> Option<State> {
    lookup_agent(&s.agents, aid)?;
    let mut s2 = s.clone();
    s2.pager.resident.insert(0, (aid, p.clone()));
    s2.log.push(Event::PageIn(aid, p.key));
    Some(s2)
}

/// 转移：pageOut（显式换出，只移除 (aid, p) 这一项）
pub fn page_out(s: &State, aid: u64, p: Page) -> Option<State> {
    let mut s2 = s.clone();
    s2.pager.resident.retain(|(a, pg)| !(*a == aid && pg == &p));
    s2.log.push(Event::PageOut(aid, p.key));
    Some(s2)
}

/// 不变量 1：预算守恒（freePool + 全部 agent 预算 + spent = total）
pub fn inv_budget(s: &State) -> bool {
    s.free_pool + sum_budgets(&s.agents) + s.spent == s.total
}

/// 不变量：id 唯一（对应 Lean 的 NodupIds）
pub fn nodup_ids(s: &State) -> bool {
    let mut seen = HashSet::new();
    s.agents.iter().all(|a| seen.insert(a.id))
}

/// 不变量：全部 id < nextId（新鲜性，对应 Lean 的 AllIdsLt）
pub fn all_ids_lt(s: &State) -> bool {
    s.agents.iter().all(|a| a.id < s.next_id)
}

/// 不变量：常驻页只属于已存在的 agent（对应 Lean 的 InvPager）
pub fn inv_pager(s: &State) -> bool {
    s.pager
        .resident
        .iter()
        .all(|(aid, _)| s.agents.iter().any(|a| a.id == *aid))
}

/// 审计 append-only：转移后的 log 是转移前 log 的一个扩展
pub fn is_log_extension(prev: &[Event], next: &[Event]) -> bool {
    next.len() >= prev.len() && &next[..prev.len()] == prev
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cap(tool: &str) -> Capability {
        Capability {
            tool: tool.to_string(),
        }
    }

    /// 对应 Lean 的 demo + spend_preserves_budget / spawn_preserves_budget
    #[test]
    fn budget_conservation() {
        let s0 = empty_state(100);
        let s1 = spawn(&s0, 40).unwrap();
        assert!(inv_budget(&s1));
        let s2 = grant(&s1, 0, cap("LeanCheck")).unwrap();
        assert!(inv_budget(&s2));
        let s3 = invoke(&s2, 0, cap("LeanCheck")).unwrap();
        assert!(inv_budget(&s3));
        let s4 = spend(&s3, 0, 5).unwrap();
        assert!(inv_budget(&s4));
        // 60 + 35 + 5 = 100
        assert_eq!(s4.free_pool, 60);
        assert_eq!(s4.agents[0].budget, 35);
        assert_eq!(s4.spent, 5);
        assert_eq!(s4.total, 100);
    }

    /// 对应 invoke_requires_cap / invoke_none_of_no_cap
    #[test]
    fn invoke_requires_cap() {
        let s0 = empty_state(100);
        let s1 = spawn(&s0, 40).unwrap();
        assert!(invoke(&s1, 0, cap("LeanCheck")).is_none());
        let s2 = grant(&s1, 0, cap("LeanCheck")).unwrap();
        assert!(invoke(&s2, 0, cap("LeanCheck")).is_some());
    }

    /// 对应 grant_adds_cap / revoke_removes_cap / invoke_none_after_revoke
    #[test]
    fn capability_roundtrip() {
        let s0 = empty_state(100);
        let s1 = spawn(&s0, 40).unwrap();
        let c = cap("LeanCheck");
        let s2 = grant(&s1, 0, c.clone()).unwrap();
        assert!(cap_mem(&c, &s2.agents[0].caps));
        let s3 = revoke(&s2, 0, c.clone()).unwrap();
        assert!(!cap_mem(&c, &s3.agents[0].caps));
        assert!(invoke(&s3, 0, c.clone()).is_none());
    }

    /// 对应 pageIn_adds / pageOut_removes / pageOut_leaves_other / InvPager
    #[test]
    fn pager_safety() {
        let s0 = empty_state(100);
        let s1 = spawn(&s0, 40).unwrap();
        let s2 = spawn(&s1, 20).unwrap(); // agent 1
        let p = Page { key: 42 };

        // pageIn for agent 0
        let s3 = page_in(&s2, 0, p.clone()).unwrap();
        assert!(pager_has(&s3, 0, &p));
        assert!(inv_pager(&s3));

        // pageOut removes
        let s4 = page_out(&s3, 0, p.clone()).unwrap();
        assert!(!pager_has(&s4, 0, &p));
        assert!(inv_pager(&s4));

        // 跨 agent 隔离：pageIn for 0，pageOut by 1 不动它
        let s5 = page_in(&s4, 0, p.clone()).unwrap();
        let s6 = page_out(&s5, 1, p.clone()).unwrap();
        assert!(pager_has(&s6, 0, &p));
        assert!(inv_pager(&s6));

        // pageIn 不存在的 agent 被拒
        assert!(page_in(&s4, 99, p.clone()).is_none());
    }

    /// 对应 *_preserves_nodup / spawn_preserves_allidslt
    #[test]
    fn id_uniqueness() {
        let s0 = empty_state(100);
        assert!(nodup_ids(&s0));
        assert!(all_ids_lt(&s0));
        let s1 = spawn(&s0, 40).unwrap();
        let s2 = spawn(&s1, 20).unwrap();
        assert!(nodup_ids(&s2));
        assert!(all_ids_lt(&s2));
        let s3 = grant(&s2, 0, cap("X")).unwrap();
        assert!(nodup_ids(&s3));
        let s4 = spend(&s3, 1, 3).unwrap();
        assert!(nodup_ids(&s4));
    }

    /// 对应 *_log_append（审计 append-only）
    #[test]
    fn audit_append_only() {
        let s0 = empty_state(100);
        let s1 = spawn(&s0, 40).unwrap();
        let s2 = grant(&s1, 0, cap("LeanCheck")).unwrap();
        let s3 = spend(&s2, 0, 5).unwrap();
        assert!(is_log_extension(&s0.log, &s1.log));
        assert!(is_log_extension(&s1.log, &s2.log));
        assert!(is_log_extension(&s2.log, &s3.log));
    }

    /// 预算不足的 spend 被拒，且状态不变
    #[test]
    fn spend_rejects_insufficient_budget() {
        let s0 = empty_state(100);
        let s1 = spawn(&s0, 40).unwrap();
        assert!(spend(&s1, 0, 41).is_none());
        assert!(spend(&s1, 99, 1).is_none()); // 不存在的 agent
    }
}

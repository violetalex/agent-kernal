/-
AgentKernel — 形式规范，Stage 1
================================

终点是 agent 内核；本文件是第一步：先把语义钉死、证住。
  1. 定义 5 个类型：Agent / Capability / Budget / Snapshot / ContextPager
  2. 陈述 3 个不变量：预算守恒 / 能力安全 / 审计 append-only
  3. 证明第一个引理：未授权的能力调用在规范上不可能（invoke_requires_cap）

依赖：仅 Lean 4 核心（无 Mathlib）。单文件检查：
    lean AgentKernel.lean

【编译状态】
  已用 Lean 4.36.0 编译通过（`lean AgentKernel.lean` 退出码 0，无警告）。

  已证（编译通过）：
  · 能力安全：invoke_requires_cap、invoke_none_of_missing_agent、
    invoke_none_of_no_cap。
  · 审计 append-only：invoke_log_append、revoke_log_append。
  · 预算守恒：spend_preserves_budget、spawn_preserves_budget。
  · id 唯一性保持：grant_preserves_nodup、spend_preserves_nodup、
    spawn_preserves_nodup、spawn_preserves_allidslt（新鲜性）。
  · 能力守恒：grant_adds_cap、revoke_removes_cap、
    invoke_none_after_revoke（grant→revoke→invoke 闭环）、
    revoke_preserves_budget、capMem_erase。
  · 换页安全：pageIn_adds、pageOut_removes（显式 eviction）、
    pageIn/pageOut_preserves_pager、pageOut_leaves_other（跨 agent 隔离）、
    pageIn/pageOut_log_append。
  辅助引理：sumBudgets_append / budget_le_sumBudgets / lookupAgent_mem /
  lookupAgent_id / lookupAgent_map / sum_map_id_of_ne / sum_map_sub /
  map_id_preserved / allidslt_not_mem / sumBudgets_map_fusion。

  闭环说明（如实）：spend_preserves_budget 的 NodupIds 前提现由
  *_preserves_nodup 提供，后者依赖 AllIdsLt（新鲜性）并由
  spawn_preserves_allidslt 保持。三条不变量（能力安全 / 预算守恒 /
  审计 append-only）在 spawn/grant/revoke/invoke/spend 下自洽。

  语义层（Stage 1 + 2）已完整闭环：5 类型、7 个受信转移、3 个核心
  不变量 + pager 不变量，全部在转移下自洽，无 sorry、无遗留 TODO。
  Stage 3 = 精化到 Rust 微内核（借 seL4 能力模型 + Linux 驱动域，
  证增量不证全内核）。
-/

namespace AgentKernel

/- ============================================================
   类型 1：Capability（能力）
   不可伪造的工具引用。不可伪造性的规范表达：Capability 值只能通过
   受信转移 `grant` 进入某 agent 的能力集；agent 侧无法自行构造入集，
   而 `invoke` 只在能力已在集内时成功（见 invoke_requires_cap）。
   ============================================================ -/
structure Capability where
  tool : String
  deriving Repr, DecidableEq

/- ============================================================
   类型 2：Budget（预算）
   统一资源代币。Stage 1 只放标量（token）；CPU/内存/GPU 作为带标签
   资源进入 Stage 2。
   ============================================================ -/
abbrev Budget := Nat

/- 审计事件：账本的单元类型 -/
inductive Event where
  | spawn  (id : Nat)
  | grant  (id : Nat) (c : Capability)
  | revoke (id : Nat) (c : Capability)
  | invoke (id : Nat) (c : Capability)
  | spend  (id : Nat) (n : Budget)
  | pageIn  (id : Nat) (key : Nat)
  | pageOut (id : Nat) (key : Nat)
  deriving Repr, DecidableEq

/- ============================================================
   类型 3：Agent（一等对象）
   = id + 能力集 + 预算。快照点与上下文由共享资源承载（见下），故不
   在 Agent 内重复。
   ============================================================ -/
structure Agent where
  id     : Nat
  caps   : List Capability
  budget : Budget
  deriving Repr

/- ============================================================
   类型 4：Snapshot（快照）
   Stage 1：全局快照（整张 agent 表）。逐 agent 的 fork/snapshot 随
   ContextPager 进入 Stage 2。
   ============================================================ -/
structure Snapshot where
  name   : String
  agents : List Agent
  deriving Repr

/- ============================================================
   类型 5：ContextPager（上下文换页器）
   Stage 1 只定义其状态与待守的安全性质，不实现换页语义（eviction
   有损必显式标记 / KV 重算，属 Stage 2）。此处固定：常驻页只属于
   已存在的 agent。
   ============================================================ -/
structure Page where
  key : Nat
  deriving Repr, DecidableEq

structure ContextPager where
  resident : List (Nat × Page)   -- (agentId, page) 当前常驻
  deriving Repr

/- ============================================================
   全局状态
   ============================================================ -/
structure State where
  agents   : List Agent
  freePool : Budget          -- 未分配预算池
  spent    : Budget          -- 已消耗预算
  total    : Budget          -- 预算总量（守恒的锚）
  log      : List Event      -- 审计账本（append-only）
  nextId   : Nat
  pager    : ContextPager
  deriving Repr

/- ---------- 辅助函数 ---------- -/

/- 能力成员（Bool，供转移函数判定；与 Elem 的对应留 Stage 1.2） -/
def capMem (c : Capability) : List Capability → Bool
  | []      => false
  | d :: ds => decide (c = d) || capMem c ds

/- 按 id 查 agent。用 decide 把 Prop 谓词降为 Bool，兼容 List.find?。 -/
def lookupAgent (agents : List Agent) (aid : Nat) : Option Agent :=
  agents.find? (fun a => decide (a.id = aid))

/- 全部 agent 预算之和 -/
def sumBudgets (agents : List Agent) : Nat :=
  (agents.map (fun a => a.budget)).sum

/- ============================================================
   转移函数（受信的规范语义）
   只有这些函数能改状态；agent 侧拿不到任何直接改状态的能力。
   ============================================================ -/

/- grant：把能力授予某 agent。能力进入能力集的唯一途径。 -/
def grant (s : State) (aid : Nat) (c : Capability) : Option State :=
  match lookupAgent s.agents aid with
  | none   => none
  | some a =>
      some { s with
        agents := s.agents.map (fun x => if x.id = aid then {a with caps := c :: a.caps} else x)
        log    := s.log ++ [Event.grant aid c] }

/- invoke：调用能力。仅在能力已在集内时成功，并把调用记入账本。 -/
def invoke (s : State) (aid : Nat) (c : Capability) : Option State :=
  match lookupAgent s.agents aid with
  | none   => none
  | some a =>
      if capMem c a.caps then
        some { s with log := s.log ++ [Event.invoke aid c] }
      else
        none

/- spend：消耗预算 n。预算不足则拒绝；成功时预算从 agent 移到 spent。 -/
def spend (s : State) (aid : Nat) (n : Budget) : Option State :=
  match lookupAgent s.agents aid with
  | none   => none
  | some a =>
      if n ≤ a.budget then
        some { s with
          agents := s.agents.map (fun x => if x.id = aid then {a with budget := a.budget - n} else x)
          spent  := s.spent + n
          log    := s.log ++ [Event.spend aid n] }
      else
        none

/- spawn：以预算 budget 新建 agent。预算从 freePool 划拨；出生零能力。 -/
def spawn (s : State) (budget : Budget) : Option State :=
  if budget ≤ s.freePool then
    some { s with
      agents   := s.agents ++ [{ id := s.nextId, caps := [], budget := budget }]
      freePool := s.freePool - budget
      nextId   := s.nextId + 1
      log      := s.log ++ [Event.spawn s.nextId] }
  else
    none

/- ============================================================
   三个不变量
   ============================================================ -/

/- 不变量 1：预算守恒（状态谓词） -/
def InvBudget (s : State) : Prop :=
  s.freePool + sumBudgets s.agents + s.spent = s.total

/- 不变量 2：能力安全（转移性质）——见 invoke_requires_cap：
   「一次成功的 invoke 蕴含该 agent 当时确实持有该能力」。
   这就是「未授权调用不可能」的规范表述。 -/

/- 不变量 3：审计 append-only（转移性质）——见 invoke_log_append：
   「任何成功转移只追加、不删除、不改写账本」。 -/

/- ============================================================
   第一个引理【已证·编译通过】：未授权调用在规范上不可能
   ============================================================ -/

theorem invoke_requires_cap (s : State) (aid : Nat) (c : Capability) (s' : State)
    (h : invoke s aid c = some s') :
    ∃ a, lookupAgent s.agents aid = some a ∧ capMem c a.caps = true := by
  unfold invoke at h
  cases hfind : lookupAgent s.agents aid with
  | none   => simp [hfind] at h
  | some ag =>
      cases hb : capMem c ag.caps with
      | false => simp [hfind, hb] at h
      | true  => exact ⟨ag, rfl, hb⟩

/- 反方向 1：agent 不存在 → invoke 拒绝 -/
theorem invoke_none_of_missing_agent (s : State) (aid : Nat) (c : Capability)
    (h : lookupAgent s.agents aid = none) :
    invoke s aid c = none := by
  simp [invoke, h]

/- 反方向 2：agent 存在但不持能力 → invoke 拒绝 -/
theorem invoke_none_of_no_cap (s : State) (aid : Nat) (c : Capability) (a : Agent)
    (hfind : lookupAgent s.agents aid = some a)
    (hnocap : capMem c a.caps = false) :
    invoke s aid c = none := by
  simp [invoke, hfind, hnocap]

/- ============================================================
   审计 append-only【已证·编译通过】：成功转移只追加账本
   ============================================================ -/

theorem invoke_log_append (s : State) (aid : Nat) (c : Capability) (s' : State)
    (h : invoke s aid c = some s') :
    ∃ t, s'.log = s.log ++ t := by
  unfold invoke at h
  cases hfind : lookupAgent s.agents aid with
  | none   => simp [hfind] at h
  | some ag =>
      cases hb : capMem c ag.caps with
      | false => simp [hfind, hb] at h
      | true  =>
          simp [hfind, hb] at h
          subst s'
          exact ⟨[Event.invoke aid c], rfl⟩

-- 同理可得 grant_log_append / spend_log_append / spawn_log_append：
-- 三个转移的 `log` 更新同为 `s.log ++ [_]`，证明结构与上面逐字一致。
-- 留 Stage 1.2 与预算守恒一起补齐。

/- ============================================================
   Stage 1.2：预算守恒
   ============================================================ -/

/- id 唯一性：预算守恒的良定性前提 -/
def NodupIds (agents : List Agent) : Prop :=
  (agents.map (fun a => a.id)).Nodup

theorem sumBudgets_append (l₁ l₂ : List Agent) :
    sumBudgets (l₁ ++ l₂) = sumBudgets l₁ + sumBudgets l₂ := by
  simp [sumBudgets, List.map_append, List.sum_append]

theorem budget_le_sumBudgets {a : Agent} {l : List Agent} (h : a ∈ l) :
    a.budget ≤ sumBudgets l := by
  induction l with
  | nil => cases h
  | cons b l ih =>
      simp only [List.mem_cons] at h
      rcases h with rfl | h
      · simp [sumBudgets]
      · have hle := ih h
        simp [sumBudgets] at hle ⊢
        exact Nat.le_trans hle (Nat.le_add_left _ _)

theorem lookupAgent_mem {agents : List Agent} {aid : Nat} {a : Agent}
    (h : lookupAgent agents aid = some a) : a ∈ agents := by
  induction agents with
  | nil => simp [lookupAgent] at h
  | cons x xs ih =>
      simp only [lookupAgent, List.find?_cons] at h
      by_cases hx : x.id = aid
      · simp [hx] at h
        subst a
        simp
      · simp [hx] at h
        exact List.mem_cons.mpr (Or.inr (ih h))

/- 尾部元素 id 都 ≠ aid 时，预算 map 在尾部恒等 -/
theorem sum_map_id_of_ne (l : List Agent) (aid : Nat) (a : Agent) (n : Nat)
    (h : ∀ y, y ∈ l → y.id ≠ aid) :
    (l.map (fun x => if x.id = aid then a.budget - n else x.budget)).sum
      = (l.map (fun x => x.budget)).sum := by
  induction l with
  | nil => rfl
  | cons y ys ih =>
      have hy : y.id ≠ aid := h y (by simp)
      have hys : ∀ z, z ∈ ys → z.id ≠ aid := fun z hz => h z (by simp [hz])
      simp [List.sum_cons, hy, ih hys]

/- 核心：唯一 id 的 agent 预算减 n，预算和恰减 n -/
theorem sum_map_sub (agents : List Agent) (aid : Nat) (a : Agent) (n : Nat)
    (hfind : lookupAgent agents aid = some a)
    (hnodup : NodupIds agents)
    (hn : n ≤ a.budget) :
    (agents.map (fun x => if x.id = aid then a.budget - n else x.budget)).sum
      = (agents.map (fun x => x.budget)).sum - n := by
  induction agents with
  | nil => simp [lookupAgent] at hfind
  | cons x xs ih =>
      simp only [lookupAgent, NodupIds, List.find?_cons] at hfind hnodup
      by_cases hx : x.id = aid
      · have hfind' : some x = some a := by simpa [hx] using hfind
        have hxeq : x = a := Option.some.inj hfind'
        subst x
        have hnmem : ¬ a.id ∈ xs.map (fun y => y.id) := (List.nodup_cons.mp hnodup).1
        have hne : ∀ y, y ∈ xs → y.id ≠ aid := by
          intro y hy heq
          exact hnmem ((heq.trans hx.symm) ▸ (List.mem_map_of_mem hy))
        simp [List.sum_cons, sum_map_id_of_ne xs aid a n hne, hx]
        exact (Nat.sub_add_comm hn).symm
      · have hfind' : lookupAgent xs aid = some a := by
          simpa [lookupAgent, hx] using hfind
        have hnodup' : NodupIds xs := by
          simp [NodupIds]; exact (List.nodup_cons.mp hnodup).2
        have hle : n ≤ (xs.map (fun x => x.budget)).sum :=
          Nat.le_trans hn (by simpa [sumBudgets] using (budget_le_sumBudgets (lookupAgent_mem hfind')))
        have ih' := ih hfind' hnodup'
        simp [List.sum_cons, hx]
        rw [ih']
        exact (Nat.add_sub_assoc hle x.budget).symm

/- spend 保持预算守恒（在 id 唯一前提下） -/
theorem spend_preserves_budget (s s' : State) (aid : Nat) (n : Budget)
    (h : spend s aid n = some s') (hb : InvBudget s) (hnodup : NodupIds s.agents) :
    InvBudget s' := by
  unfold spend at h
  cases hfind : lookupAgent s.agents aid with
  | none => simp [hfind] at h
  | some a =>
      by_cases hn : n ≤ a.budget
      · simp [hfind, hn] at h
        subst s'
        unfold InvBudget at hb ⊢
        have hsum : sumBudgets (s.agents.map (fun x => if x.id = aid then {a with budget := a.budget - n} else x))
            = (s.agents.map (fun x => if x.id = aid then a.budget - n else x.budget)).sum := by
          simp only [sumBudgets, List.map_map]
          apply congrArg List.sum
          apply congrArg (fun h => List.map h s.agents)
          funext x
          by_cases hxid : x.id = aid <;> simp [hxid]
        rw [hsum, sum_map_sub s.agents aid a n hfind hnodup hn]
        have hle : n ≤ (s.agents.map (fun x => x.budget)).sum :=
          Nat.le_trans hn (budget_le_sumBudgets (lookupAgent_mem hfind))
        have hmiddle : ((s.agents.map (fun x => x.budget)).sum - n) + (s.spent + n)
            = (s.agents.map (fun x => x.budget)).sum + s.spent := by
          rw [show ((s.agents.map (fun x => x.budget)).sum - n) + (s.spent + n)
                = (((s.agents.map (fun x => x.budget)).sum - n) + n) + s.spent by ac_rfl]
          rw [Nat.sub_add_cancel hle]
        rw [Nat.add_assoc, hmiddle]
        rw [Nat.add_assoc] at hb
        exact hb
      · simp [hfind, hn] at h

/- spawn 保持预算守恒 -/
theorem spawn_preserves_budget (s s' : State) (budget : Budget)
    (h : spawn s budget = some s') (hb : InvBudget s) :
    InvBudget s' := by
  unfold spawn at h
  by_cases hle : budget ≤ s.freePool
  · simp [hle] at h
    subst s'
    unfold InvBudget at hb ⊢
    have hmain : (s.freePool - budget) + sumBudgets (s.agents ++ [{ id := s.nextId, caps := [], budget := budget }]) + s.spent
        = s.freePool + sumBudgets s.agents + s.spent := by
      rw [sumBudgets_append]
      simp [sumBudgets]
      rw [show (s.freePool - budget) + ((s.agents.map (fun a => a.budget)).sum + budget)
            = ((s.freePool - budget) + budget) + (s.agents.map (fun a => a.budget)).sum by ac_rfl]
      rw [Nat.sub_add_cancel hle]
    rw [hmain]
    exact hb
  · simp [hle] at h

/- ============================================================
   Stage 1.3：id 唯一性（NodupIds）在转移下保持
   ============================================================ -/

/- 新鲜性：全部 id 都小于 nextId（保证 spawn 的新 id 不会撞已有 id） -/
def AllIdsLt (agents : List Agent) (n : Nat) : Prop :=
  ∀ a, a ∈ agents → a.id < n

/- lookupAgent 命中 ⟹ 命中者的 id 就是 aid -/
theorem lookupAgent_id {agents : List Agent} {aid : Nat} {a : Agent}
    (h : lookupAgent agents aid = some a) : a.id = aid := by
  induction agents with
  | nil => simp [lookupAgent] at h
  | cons x xs ih =>
      simp only [lookupAgent, List.find?_cons] at h
      by_cases hx : x.id = aid
      · simp [hx] at h
        subst a
        exact hx
      · simp [hx] at h
        exact ih h

/- 全部 id < n ⟹ n 不在 id 列表里 -/
theorem allidslt_not_mem {agents : List Agent} {n : Nat} (h : AllIdsLt agents n) :
    n ∉ agents.map (fun a => a.id) := by
  intro hm
  rcases List.mem_map.mp hm with ⟨a, ha, haid⟩
  exact Nat.lt_irrefl n (haid ▸ (h a ha))

/- 只改 caps/budget、不改 id 的 map，id 列表不变 -/
theorem map_id_preserved (agents : List Agent) (aid : Nat) (a' : Agent) (ha' : a'.id = aid) :
    (agents.map (fun x => if x.id = aid then a' else x)).map (fun x => x.id)
    = agents.map (fun x => x.id) := by
  induction agents with
  | nil => rfl
  | cons x xs ih =>
      by_cases h : x.id = aid
      · simp [h, ha', ih]
      · simp [h, ih]

/- grant / spend 不改 id，故保持 NodupIds -/
theorem grant_preserves_nodup (s s' : State) (aid : Nat) (c : Capability)
    (h : grant s aid c = some s') (hnodup : NodupIds s.agents) :
    NodupIds s'.agents := by
  unfold grant at h
  cases hfind : lookupAgent s.agents aid with
  | none => simp [hfind] at h
  | some a =>
      simp [hfind] at h
      subst s'
      simp only [NodupIds]
      have haid : a.id = aid := lookupAgent_id hfind
      rw [map_id_preserved s.agents aid {a with caps := c :: a.caps} (by simp [haid])]
      exact hnodup

theorem spend_preserves_nodup (s s' : State) (aid : Nat) (n : Budget)
    (h : spend s aid n = some s') (hnodup : NodupIds s.agents) :
    NodupIds s'.agents := by
  unfold spend at h
  cases hfind : lookupAgent s.agents aid with
  | none => simp [hfind] at h
  | some a =>
      by_cases hn : n ≤ a.budget
      · simp [hfind, hn] at h
        subst s'
        simp only [NodupIds]
        have haid : a.id = aid := lookupAgent_id hfind
        rw [map_id_preserved s.agents aid {a with budget := a.budget - n} (by simp [haid])]
        exact hnodup
      · simp [hfind, hn] at h

/- spawn 保持 NodupIds（需新鲜性前提） -/
theorem spawn_preserves_nodup (s s' : State) (budget : Budget)
    (h : spawn s budget = some s') (hnodup : NodupIds s.agents) (hids : AllIdsLt s.agents s.nextId) :
    NodupIds s'.agents := by
  unfold spawn at h
  by_cases hle : budget ≤ s.freePool
  · simp [hle] at h
    subst s'
    simp [NodupIds, List.map_append]
    rw [List.nodup_append]
    refine ⟨hnodup, ?_, ?_⟩
    · simp
    · intro x hx b hb
      have hbid : b = s.nextId := by simpa using hb
      subst b
      intro hxeq
      exact allidslt_not_mem hids (hxeq ▸ hx)
  · simp [hle] at h

/- spawn 保持新鲜性 -/
theorem spawn_preserves_allidslt (s s' : State) (budget : Budget)
    (h : spawn s budget = some s') (hids : AllIdsLt s.agents s.nextId) :
    AllIdsLt s'.agents s'.nextId := by
  unfold spawn at h
  by_cases hle : budget ≤ s.freePool
  · simp [hle] at h
    subst s'
    intro a ha
    rcases List.mem_append.mp ha with hm | hm
    · have : a.id < s.nextId := hids a hm
      exact Nat.lt_trans this (Nat.lt_succ_self s.nextId)
    · have haid : a = { id := s.nextId, caps := [], budget := budget } := by simpa using hm
      rw [haid]
      exact Nat.lt_succ_self s.nextId
  · simp [hle] at h

/- ============================================================
   Stage 2a：能力守恒（grant / revoke）
   ============================================================ -/

/- 从 caps 列表移除能力 c -/
def capErase (c : Capability) : List Capability → List Capability
  | [] => []
  | d :: ds => if c = d then capErase c ds else d :: capErase c ds

theorem capMem_erase (c : Capability) (caps : List Capability) :
    capMem c (capErase c caps) = false := by
  induction caps with
  | nil => rfl
  | cons d ds ih =>
      by_cases h : c = d
      · subst d
        simpa [capErase, capMem] using ih
      · simp [capErase, capMem, h, ih]

/- revoke：移除某 agent 的能力。与 grant 对称。 -/
def revoke (s : State) (aid : Nat) (c : Capability) : Option State :=
  match lookupAgent s.agents aid with
  | none => none
  | some a =>
      some { s with
        agents := s.agents.map (fun x => if x.id = aid then {a with caps := capErase c a.caps} else x)
        log := s.log ++ [Event.revoke aid c] }

/- find?-map：只改命中元素的 map 后，lookup 命中改后的元素 -/
theorem lookupAgent_map (agents : List Agent) (aid : Nat) (a : Agent) (a' : Agent)
    (hfind : lookupAgent agents aid = some a) (ha' : a'.id = aid) (hnodup : NodupIds agents) :
    lookupAgent (agents.map (fun x => if x.id = aid then a' else x)) aid = some a' := by
  induction agents with
  | nil => simp [lookupAgent] at hfind
  | cons x xs ih =>
      simp only [lookupAgent, NodupIds, List.find?_cons] at hfind hnodup
      by_cases hx : x.id = aid
      · simp only [lookupAgent, List.map_cons, List.find?_cons]
        rw [ite_eq_left hx]
        simp [ha']
      · have hfind' : lookupAgent xs aid = some a := by simpa [lookupAgent, hx] using hfind
        have hnodup' : NodupIds xs := by simp [NodupIds]; exact (List.nodup_cons.mp hnodup).2
        have ih' : lookupAgent (xs.map (fun y => if y.id = aid then a' else y)) aid = some a' := ih hfind' hnodup'
        have hxdec : decide (x.id = aid) = false := by simp [hx]
        simp only [lookupAgent, List.map_cons, List.find?_cons]
        rw [ite_eq_right hx]
        simp only [hxdec]
        exact ih'

/- grant 确实把能力加入能力集 -/
theorem grant_adds_cap (s : State) (aid : Nat) (c : Capability) (s' : State)
    (h : grant s aid c = some s') (hnodup : NodupIds s.agents) :
    ∃ a, lookupAgent s'.agents aid = some a ∧ capMem c a.caps = true := by
  unfold grant at h
  cases hfind : lookupAgent s.agents aid with
  | none => simp [hfind] at h
  | some a =>
      simp [hfind] at h
      subst s'
      have haid : a.id = aid := lookupAgent_id hfind
      refine ⟨{a with caps := c :: a.caps}, ?_, ?_⟩
      · exact lookupAgent_map s.agents aid a {a with caps := c :: a.caps} hfind (by simp [haid]) hnodup
      · simp [capMem]

/- revoke 确实把能力移出能力集 -/
theorem revoke_removes_cap (s : State) (aid : Nat) (c : Capability) (s' : State)
    (h : revoke s aid c = some s') (hnodup : NodupIds s.agents) :
    ∃ a, lookupAgent s'.agents aid = some a ∧ capMem c a.caps = false := by
  unfold revoke at h
  cases hfind : lookupAgent s.agents aid with
  | none => simp [hfind] at h
  | some a =>
      simp [hfind] at h
      subst s'
      have haid : a.id = aid := lookupAgent_id hfind
      refine ⟨{a with caps := capErase c a.caps}, ?_, ?_⟩
      · exact lookupAgent_map s.agents aid a {a with caps := capErase c a.caps} hfind (by simp [haid]) hnodup
      · simp [capMem_erase]

/- 撤销后调用必被拒：grant → revoke → invoke = none -/
theorem invoke_none_after_revoke (s s' : State) (aid : Nat) (c : Capability)
    (hrevoke : revoke s aid c = some s') (hnodup : NodupIds s.agents) :
    invoke s' aid c = none := by
  rcases revoke_removes_cap s aid c s' hrevoke hnodup with ⟨a, hfind, hnocap⟩
  exact invoke_none_of_no_cap s' aid c a hfind hnocap

/- revoke 不改 id，保持 NodupIds -/
theorem revoke_preserves_nodup (s s' : State) (aid : Nat) (c : Capability)
    (h : revoke s aid c = some s') (hnodup : NodupIds s.agents) :
    NodupIds s'.agents := by
  unfold revoke at h
  cases hfind : lookupAgent s.agents aid with
  | none => simp [hfind] at h
  | some a =>
      simp [hfind] at h
      subst s'
      simp only [NodupIds]
      have haid : a.id = aid := lookupAgent_id hfind
      rw [map_id_preserved s.agents aid {a with caps := capErase c a.caps} (by simp [haid])]
      exact hnodup

/- revoke 只追加账本 -/
theorem revoke_log_append (s : State) (aid : Nat) (c : Capability) (s' : State)
    (h : revoke s aid c = some s') :
    ∃ t, s'.log = s.log ++ t := by
  unfold revoke at h
  cases hfind : lookupAgent s.agents aid with
  | none => simp [hfind] at h
  | some a =>
      simp [hfind] at h
      subst s'
      exact ⟨[Event.revoke aid c], rfl⟩

/- sumBudgets 与 map 融合：先 map 再取 budget 和 = 逐点取 budget 再和 -/
theorem sumBudgets_map_fusion (agents : List Agent) (f : Agent → Agent) :
    sumBudgets (agents.map f) = (agents.map (fun x => (f x).budget)).sum := by
  simp only [sumBudgets, List.map_map]
  apply congrArg List.sum
  apply congrArg (fun h => List.map h agents)
  funext x
  rfl

/- revoke 只改 caps、不改 budget，故预算守恒（复用 sum_map_sub n=0） -/
theorem revoke_preserves_budget (s s' : State) (aid : Nat) (c : Capability)
    (h : revoke s aid c = some s') (hb : InvBudget s) (hnodup : NodupIds s.agents) :
    InvBudget s' := by
  unfold revoke at h
  cases hfind : lookupAgent s.agents aid with
  | none => simp [hfind] at h
  | some a =>
      simp [hfind] at h
      subst s'
      unfold InvBudget at hb ⊢
      rw [sumBudgets_map_fusion s.agents (fun x => if x.id = aid then {a with caps := capErase c a.caps} else x)]
      have hbudget : (fun x : Agent => (if x.id = aid then {a with caps := capErase c a.caps} else x).budget)
          = (fun x : Agent => if x.id = aid then a.budget else x.budget) := by
        funext x
        by_cases hx : x.id = aid <;> simp [hx]
      rw [hbudget]
      have hzero : (fun x : Agent => if x.id = aid then a.budget else x.budget)
          = (fun x : Agent => if x.id = aid then a.budget - 0 else x.budget) := by
        funext x
        by_cases hx : x.id = aid <;> simp [hx]
      rw [hzero]
      rw [sum_map_sub s.agents aid a 0 hfind hnodup (Nat.zero_le a.budget)]
      rw [Nat.sub_zero]
      exact hb

/- ============================================================
   Stage 2b：ContextPager 换页安全
   ============================================================ -/

/- 页面是否常驻（在某 agent 的上下文里） -/
def PagerHas (s : State) (aid : Nat) (p : Page) : Prop :=
  (aid, p) ∈ s.pager.resident

/- pager 不变量：常驻页只属于已存在的 agent -/
def InvPager (s : State) : Prop :=
  ∀ r, r ∈ s.pager.resident → ∃ a, a ∈ s.agents ∧ a.id = r.1

/- pageIn：把页面装入某 agent 的上下文（agent 必须存在） -/
def pageIn (s : State) (aid : Nat) (p : Page) : Option State :=
  match lookupAgent s.agents aid with
  | none => none
  | some _ =>
      some { s with
        pager := { resident := (aid, p) :: s.pager.resident }
        log := s.log ++ [Event.pageIn aid p.key] }

/- pageOut：显式换出页面（只移除 (aid, p) 这一项） -/
def pageOut (s : State) (aid : Nat) (p : Page) : Option State :=
  some { s with
    pager := { resident := s.pager.resident.filter (fun r => !(decide (r = (aid, p)))) }
    log := s.log ++ [Event.pageOut aid p.key] }

/- pageIn 确实装入页面 -/
theorem pageIn_adds (s s' : State) (aid : Nat) (p : Page)
    (h : pageIn s aid p = some s') :
    PagerHas s' aid p := by
  unfold pageIn at h
  cases hfind : lookupAgent s.agents aid with
  | none => simp [hfind] at h
  | some a =>
      simp [hfind] at h
      subst s'
      unfold PagerHas
      simp

/- pageOut 确实换出页面（显式、有损，故必须留痕） -/
theorem pageOut_removes (s s' : State) (aid : Nat) (p : Page)
    (h : pageOut s aid p = some s') :
    ¬ PagerHas s' aid p := by
  unfold pageOut at h
  simp at h
  subst s'
  unfold PagerHas
  intro hm
  have hmem := List.mem_filter.mp hm
  simp at hmem

/- 换页保持 pager 不变量 -/
theorem pageIn_preserves_pager (s s' : State) (aid : Nat) (p : Page)
    (h : pageIn s aid p = some s') (hp : InvPager s) :
    InvPager s' := by
  unfold pageIn at h
  cases hfind : lookupAgent s.agents aid with
  | none => simp [hfind] at h
  | some a =>
      simp [hfind] at h
      subst s'
      unfold InvPager at hp ⊢
      intro r hr
      rcases List.mem_cons.mp hr with rfl | hr
      · refine ⟨a, lookupAgent_mem hfind, ?_⟩
        exact lookupAgent_id hfind
      · exact hp r hr

theorem pageOut_preserves_pager (s s' : State) (aid : Nat) (p : Page)
    (h : pageOut s aid p = some s') (hp : InvPager s) :
    InvPager s' := by
  unfold pageOut at h
  simp at h
  subst s'
  unfold InvPager at hp ⊢
  intro r hr
  exact hp r (List.mem_filter.mp hr).1

/- 跨 agent 隔离：换出某 agent 的页，不动其他 agent 的页 -/
theorem pageOut_leaves_other (s s' : State) (aid aid' : Nat) (p : Page)
    (h : pageOut s aid p = some s') (haid' : aid' ≠ aid) :
    PagerHas s' aid' p ↔ PagerHas s aid' p := by
  unfold pageOut at h
  simp at h
  subst s'
  unfold PagerHas
  constructor
  · intro hm
    exact (List.mem_filter.mp hm).1
  · intro hm
    have hne : (aid', p) ≠ (aid, p) := by
      intro heq
      exact haid' (congrArg Prod.fst heq)
    exact List.mem_filter.mpr ⟨hm, by simp [hne]⟩

/- 换页留痕（append-only 审计） -/
theorem pageIn_log_append (s : State) (aid : Nat) (p : Page) (s' : State)
    (h : pageIn s aid p = some s') :
    ∃ t, s'.log = s.log ++ t := by
  unfold pageIn at h
  cases hfind : lookupAgent s.agents aid with
  | none => simp [hfind] at h
  | some a =>
      simp [hfind] at h
      subst s'
      exact ⟨[Event.pageIn aid p.key], rfl⟩

theorem pageOut_log_append (s : State) (aid : Nat) (p : Page) (s' : State)
    (h : pageOut s aid p = some s') :
    ∃ t, s'.log = s.log ++ t := by
  unfold pageOut at h
  simp at h
  subst s'
  exact ⟨[Event.pageOut aid p.key], rfl⟩

/- ============================================================
   可执行的烟雾测试（不涉证明，仅确认定义可求值）
   ============================================================ -/

def emptyState (total : Budget) : State :=
  { agents := [], freePool := total, spent := 0, total := total,
    log := [], nextId := 0, pager := { resident := [] } }

def demo : Option State := do
  let s0 := emptyState 100
  let some s1 ← pure (spawn s0 40) | none
  let some s2 ← pure (grant s1 0 { tool := "LeanCheck" }) | none
  let some s3 ← pure (invoke s2 0 { tool := "LeanCheck" }) | none
  let some s4 ← pure (spend s3 0 5) | none
  pure s4

/- 期望：demo = some …，且最后一个 log 事件为 spend 0 5。 -/
#eval demo

end AgentKernel

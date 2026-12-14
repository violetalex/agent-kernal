/-!
  微内核不变量逻辑的 Lean 模型 + 三不变量证明（纯 Init，无 Mathlib）。

  这是 `microkernel/state/src/lib.rs`（`KernelState`）的忠实镜像。
  预算用 `Int`（减法干净），能力/审计用 `Nat`。

  三不变量：
    1) 预算守恒：sum(budgets) + spent = 初始总量
    2) 能力守恒：total_caps = sum(map length caps)
    3) 审计 append-only：checksum(audit) = audit_checksum
-/

def INITIAL_TOTAL : Int := 64          -- INITIAL_BUDGET * MAX_TASKS
def INITIAL_BUDGET : Int := 8
def MAX_TASKS : Nat := 8

/-- 审计条目。 -/
structure AuditEntry where
  op : Nat
  task : Nat
  arg : Nat
deriving Repr

/-- 快照：预算 + 能力集检查点。 -/
structure Snapshot where
  budget : Int
  caps : List Nat
deriving Repr

/-- 内核状态。 -/
structure KernelState where
  budgets : List Int            -- 每任务预算
  spent : Int                   -- 累计消耗
  caps : List (List Nat)        -- 每任务能力集
  total_caps : Nat              -- 能力引用总数
  audit : List AuditEntry       -- 审计日志（只追加）
  audit_checksum : Nat          -- 校验和
  snapshots : List (Option Snapshot)  -- 每任务快照槽
deriving Repr

/-- 单条审计的校验和贡献。 -/
def entry_checksum (e : AuditEntry) : Nat := e.op + e.task + e.arg

/-- 审计日志校验和。 -/
def checksum : List AuditEntry → Nat
  | [] => 0
  | e :: rest => entry_checksum e + checksum rest

/-- 不变量 1：预算守恒。 -/
def budget_ok (s : KernelState) : Prop := s.budgets.sum + s.spent = INITIAL_TOTAL

/-- 不变量 2：能力守恒。 -/
def cap_ok (s : KernelState) : Prop := s.total_caps = (s.caps.map List.length).sum

/-- 不变量 3：审计 append-only（校验和一致）。 -/
def audit_ok (s : KernelState) : Prop := checksum s.audit = s.audit_checksum

/-- 总不变量。 -/
def invariant (s : KernelState) : Prop := budget_ok s ∧ cap_ok s ∧ audit_ok s

/-- 初始状态。 -/
def init : KernelState := {
  budgets := List.replicate MAX_TASKS INITIAL_BUDGET,
  spent := 0,
  caps := List.replicate MAX_TASKS [],
  total_caps := 0,
  audit := [],
  audit_checksum := 0,
  snapshots := List.replicate MAX_TASKS (none : Option Snapshot)
}

/-- 初始状态满足不变量。 -/
theorem init_invariant : invariant init := by
  unfold invariant budget_ok cap_ok audit_ok
  native_decide

/-! ## 通用引理：List.set 与 List.sum -/

/-- 把第 i 个元素换成 x，sum 与 y 的关系（Int 版）。 -/
theorem sum_set_int {l : List Int} {i : Nat} {x y : Int} (h : l[i]? = some y) :
    (l.set i x).sum + y = l.sum + x := by
  induction l generalizing i x y with
  | nil => simp at h
  | cons a t ih =>
    cases i with
    | zero => simp at h ⊢; omega
    | succ j => simp at h ⊢; have hih := ih (i := j) (x := x) (y := y) h; omega

/-- 把第 i 个元素换成 x，sum 与 y 的关系（Nat 版，只用于加法场景）。 -/
theorem sum_set_nat {l : List Nat} {i : Nat} {x y : Nat} (h : l[i]? = some y) :
    (l.set i x).sum + y = l.sum + x := by
  induction l generalizing i x y with
  | nil => simp at h
  | cons a t ih =>
    cases i with
    | zero => simp at h ⊢; omega
    | succ j => simp at h ⊢; have hih := ih (i := j) (x := x) (y := y) h; omega

/-! ## 不变量 3：审计 append-only -/

theorem checksum_append (a : List AuditEntry) (e : AuditEntry) :
    checksum (a ++ [e]) = checksum a + entry_checksum e := by
  induction a with
  | nil => simp [checksum, entry_checksum]
  | cons h t ih => simp [checksum, ih, Nat.add_assoc]

theorem audit_append_preserves {s : KernelState} (e : AuditEntry) (h : audit_ok s) :
    audit_ok { s with
      audit := s.audit ++ [e],
      audit_checksum := s.audit_checksum + entry_checksum e } := by
  unfold audit_ok
  rw [checksum_append, h]

/-! ## 不变量 1：预算守恒 -/

/-- send 扣 1 预算：预算守恒。 -/
theorem send_preserves_budget {s : KernelState} {task : Nat} {b : Int}
    (hget : s.budgets[task]? = some b) (h : budget_ok s) :
    budget_ok { s with
      budgets := s.budgets.set task (b - 1),
      spent := s.spent + 1 } := by
  have hsum := sum_set_int (l := s.budgets) (i := task) (x := b - 1) (y := b) hget
  unfold budget_ok at h
  change (s.budgets.set task (b - 1)).sum + (s.spent + 1) = INITIAL_TOTAL
  omega

/-! ## 不变量 2：能力守恒 -/

/-- copy：dst 能力集加一，total_caps 加一。 -/
theorem copy_preserves_cap {s : KernelState} {dst : Nat} {cap : Nat}
    (hget : s.caps[dst]? = some cs) (h : cap_ok s) :
    cap_ok { s with
      caps := s.caps.set dst (cs ++ [cap]),
      total_caps := s.total_caps + 1 } := by
  have hsum := sum_set_nat (l := s.caps.map List.length) (i := dst)
    (x := (cs ++ [cap]).length) (y := cs.length) (by simp [hget])
  unfold cap_ok at h ⊢
  simp [List.length_append] at hsum ⊢
  omega

/-! ## 三不变量合体 -/

/-- 初始状态 + 审计追加后仍满足不变量。 -/
theorem init_after_append (e : AuditEntry) :
    invariant { init with
      audit := init.audit ++ [e],
      audit_checksum := init.audit_checksum + entry_checksum e } := by
  unfold invariant
  constructor
  · change budget_ok init; unfold budget_ok; native_decide
  · constructor
    · change cap_ok init; unfold cap_ok; native_decide
    · apply audit_append_preserves
      unfold audit_ok; rfl

/-! ## 只追加审计的操作保持不变量（通用助手） -/

/-- 只追加一条审计、不碰预算/能力/总数：整条不变量保持。 -/
theorem invariant_of_audit_append {s : KernelState} (e : AuditEntry) (h : invariant s) :
    invariant { s with
      audit := s.audit ++ [e],
      audit_checksum := s.audit_checksum + entry_checksum e } := by
  unfold invariant at h ⊢
  rcases h with ⟨hb, hc, ha⟩
  constructor
  · change budget_ok s; exact hb
  constructor
  · change cap_ok s; exact hc
  · exact audit_append_preserves e ha

/-! ## 完整操作：create / receive / snapshot（revoke/grant/restore 见下一步） -/

/-- create：给 task 加一个能力、total_caps+1、追加审计。 -/
theorem create_preserves {s : KernelState} {task cap : Nat}
    (hget : s.caps[task]? = some cs) (h : invariant s) :
    invariant { s with
      caps := s.caps.set task (cs ++ [cap]),
      total_caps := s.total_caps + 1,
      audit := s.audit ++ [AuditEntry.mk 2 task cap],
      audit_checksum := s.audit_checksum + entry_checksum (AuditEntry.mk 2 task cap) } := by
  unfold invariant at h ⊢
  rcases h with ⟨hb, hc, ha⟩
  constructor
  · change budget_ok s; exact hb
  constructor
  · have hcap := copy_preserves_cap (s := s) (dst := task) (cap := cap) hget hc
    change cap_ok { s with caps := s.caps.set task (cs ++ [cap]), total_caps := s.total_caps + 1 }
    exact hcap
  · exact audit_append_preserves (AuditEntry.mk 2 task cap) ha

/-- receive：只追加审计。 -/
theorem receive_preserves {s : KernelState} {task msg : Nat} (h : invariant s) :
    invariant { s with
      audit := s.audit ++ [AuditEntry.mk 4 task msg],
      audit_checksum := s.audit_checksum + entry_checksum (AuditEntry.mk 4 task msg) } :=
  invariant_of_audit_append (AuditEntry.mk 4 task msg) h

/-- snapshot：把快照写入槽（内容不进三不变量）、追加审计。 -/
theorem snapshot_preserves {s : KernelState} {task a : Nat} {snap : Snapshot} (h : invariant s) :
    invariant { s with
      snapshots := s.snapshots.set task (some snap),
      audit := s.audit ++ [AuditEntry.mk 12 task a],
      audit_checksum := s.audit_checksum + entry_checksum (AuditEntry.mk 12 task a) } := by
  unfold invariant at h ⊢
  rcases h with ⟨hb, hc, ha⟩
  constructor
  · change budget_ok s; exact hb
  constructor
  · change cap_ok s; exact hc
  · exact audit_append_preserves (AuditEntry.mk 12 task a) ha

/-! ## restore：回滚到快照，调整 spent/total_caps 维持守恒 -/

/-- restore 回滚 task 的预算+能力集到快照值：三不变量保持。 -/
theorem restore_preserves {s : KernelState} {task a : Nat} {sb : Int} {sc : List Nat}
    (_hget_snap : s.snapshots[task]? = some ({ budget := sb, caps := sc } : Snapshot))  -- 忠实前置：restore 只回滚到已存快照；内容不进三不变量
    (hget_b : s.budgets[task]? = some cb) (hget_c : s.caps[task]? = some cc) (h : invariant s) :
    invariant { s with
      budgets := s.budgets.set task sb,
      spent := s.spent - (sb - cb),
      caps := s.caps.set task sc,
      total_caps := s.total_caps + sc.length - cc.length,
      audit := s.audit ++ [AuditEntry.mk 13 task a],
      audit_checksum := s.audit_checksum + entry_checksum (AuditEntry.mk 13 task a) } := by
  unfold invariant at h ⊢
  rcases h with ⟨hb, hc, ha⟩
  unfold budget_ok at hb
  unfold cap_ok at hc
  constructor
  · have hb_sum := sum_set_int (l := s.budgets) (i := task) (x := sb) (y := cb) hget_b
    change (s.budgets.set task sb).sum + (s.spent - (sb - cb)) = INITIAL_TOTAL
    omega
  constructor
  · have hc_sum := sum_set_nat (l := s.caps.map List.length) (i := task)
      (x := sc.length) (y := cc.length) (by simp [hget_c])
    change s.total_caps + sc.length - cc.length = ((s.caps.set task sc).map List.length).sum
    simp
    omega
  · exact audit_append_preserves (AuditEntry.mk 13 task a) ha

/-! ## 列表擦除：CapSet.remove 的忠实镜像 -/

/-- 从列表移除第一个等于 a 的元素（命题相等）。忠实对应 `CapSet.remove` 的「count 减 1」语义。 -/
def removeOne (a : Nat) : List Nat → List Nat
  | [] => []
  | x :: xs => if x = a then xs else x :: removeOne a xs

/-- 若 a ∈ l，则 removeOne 让长度减 1（写作 +1 形式避开 Nat 减法）。 -/
theorem removeOne_length {a : Nat} {l : List Nat} (h : a ∈ l) :
    (removeOne a l).length + 1 = l.length := by
  induction l with
  | nil => simp at h
  | cons x xs ih =>
    by_cases hx : x = a
    · simp [removeOne, hx]
    · simp [removeOne, hx]
      simp at h
      cases h with
      | inl heq => exact False.elim (hx heq.symm)
      | inr hxs =>
        have ih' := ih hxs
        omega

/-! ## revoke：移除一个能力，total_caps 减 1 -/

/-- revoke 移除 target 持有的 cap：能力守恒。 -/
theorem revoke_preserves_cap {s : KernelState} {target cap : Nat}
    (hget : s.caps[target]? = some cs) (hmem : cap ∈ cs) (h : cap_ok s) :
    cap_ok { s with
      caps := s.caps.set target (removeOne cap cs),
      total_caps := s.total_caps - 1 } := by
  have hlen := removeOne_length hmem
  have hsum := sum_set_nat (l := s.caps.map List.length) (i := target)
    (x := (removeOne cap cs).length) (y := cs.length) (by simp [hget])
  unfold cap_ok at h ⊢
  simp at hsum ⊢
  omega

/-! ## grant：把能力从 task 转移给 dst（总数不变） -/

/-- grant 转移能力：源 −1、目标 +1，能力守恒（要求 task ≠ dst）。 -/
theorem grant_preserves_cap {s : KernelState} {task dst cap : Nat}
    (hne : task ≠ dst) (hget_t : s.caps[task]? = some cs_t) (hget_d : s.caps[dst]? = some cs_d)
    (hmem : cap ∈ cs_t) (h : cap_ok s) :
    cap_ok { s with
      caps := (s.caps.set task (removeOne cap cs_t)).set dst (cs_d ++ [cap]) } := by
  have hlen := removeOne_length hmem
  have h1 := sum_set_nat (l := s.caps.map List.length) (i := task)
    (x := (removeOne cap cs_t).length) (y := cs_t.length) (by simp [hget_t])
  have hget2 : ((s.caps.map List.length).set task (removeOne cap cs_t).length)[dst]? = some cs_d.length := by
    simp [hne, hget_d]
  have h2 := sum_set_nat (l := (s.caps.map List.length).set task (removeOne cap cs_t).length) (i := dst)
    (x := (cs_d ++ [cap]).length) (y := cs_d.length) hget2
  have hmid : ((s.caps.map List.length).set task (removeOne cap cs_t).length).sum + 1 = (s.caps.map List.length).sum := by
    omega
  unfold cap_ok at h ⊢
  simp [List.length_append] at h1 h2 hmid ⊢
  omega

# 可证 agent 内核：三层对应与验证状态（中期小结）

目标：让「Agent」成为第一类调度/资源对象，而不是普通进程。路线是**形式方法**：先在 Lean 写语义并证不变量，再把同一套不变量落到真微内核里。

## 一、三层架构

| 层 | 载体 | 内容 | 状态 |
|---|---|---|---|
| L1 语义 | `AgentKernel.lean` | 5 类型 + 3 不变量 + 若干定理，`no sorry` | ✅ 完成 |
| L2 纯状态机 | `microkernel/state/` | `KernelState`（无副作用、无 unsafe） | ✅ 完成 |
| L3 真微内核 | `microkernel/kernel/` | ring 3 用户态、syscall、IPC、地址空间隔离 | ✅ 完成 |

L1 和 L2/L3 目前是**忠实实例化**关系（L2 按 L1 的语义写，L3 按 L2 的逻辑跑），尚未做「L2 形式满足 L1」的机器证明（那是 Creusot/Aeneas 的方向，见第四节）。

## 二、Lean 5 类型 → L2 → L3

| Lean 类型 | L2（state crate） | L3（内核） |
|---|---|---|
| `Agent` | 任务索引 `task: usize` | `Task`（id/user栈/kernel栈/CR3/状态） |
| `Capability` | `cap id: u64` + `CapSet`（每任务能力集） | 同左，内核每次 send/receive/grant 前校验持有 |
| `Budget` | `budgets[i]` + `spent` | 同左，`send` 扣 1 |
| `Snapshot` | `snapshots[i]`（预算+能力集检查点） | `snapshot`/`restore` syscall |
| `ContextPager` | —（纯逻辑无页表） | `create_address_space`：每任务独立页表 + CR3 切换 |

## 三、Lean 不变量/定理 → L2 → L3 → 验证

| Lean 定理 | L2 `check_invariants` | L3 运行时 | proptest |
|---|---|---|---|
| 能力安全 | —（结构保证：只校验持有着） | syscall 前查 `CapSet.contains` | ✅ |
| 预算守恒 | `sum(budgets)+spent == 初始总量` | 同左 | ✅ |
| 能力守恒 | `total_caps == 各任务能力数之和` | 同左 | ✅ |
| 审计 append-only | `recompute_checksum == 存储校验和` | 同左 | ✅ |
| revoke 不动预算 | `revoke` 不碰 `budgets/spent` | 同左 | ✅ |
| id 唯一性 | `next_cap_id` 单调递增 | 同左 | ✅（结构保证） |

> 说明：L2/L3 的 `check_invariants` 是 Lean 定理的**运行时影子**——它不替代形式证明，但在每一次状态转移后都能查。proptest 用随机操作序列把「恰好成立」升级成「可重复验证成立」。

## 四、验证层级（诚实边界）

| 层级 | 手段 | 强度 | 状态 |
|---|---|---|---|
| 形式证明 | Lean 定理 | 最强（全称量化） | ✅ L1 已证（对 L1 模型）+ ✅ `KernelState.lean` 16 定理、8/8 操作全覆盖（对 L2 的忠实 Lean 镜像） |
| property test | proptest | 中等（采样） | ✅ L2（256 用例 × ≤300 操作） |
| 运行时校验 | `check_invariants` | 最弱（单点） | ✅ L3（syscall 8） |

**形式精化状态（如实）**：
- 自动化精化（Aeneas/Charon 把 Rust 翻译成 Lean 再证等价）**被网络堵死**——github 直连不通、Charon 需要特定 nightly、gh-proxy 仅 ~80KB/s。本轮尝试后未走通工具链。
- 改做**手动精化**：`KernelState.lean`（项目根目录）是 `state` crate 的忠实 Lean 镜像，**16 条定理无 `sorry` 机器证明**，8/8 操作各一条不变量保持定理（create/grant/copy/revoke/send/receive/snapshot/restore），另含 `init_invariant`/`init_after_append`、列表引理 `sum_set_int`/`sum_set_nat`/`removeOne_length`、审计引理 `checksum_append`/`audit_append_preserves`/`invariant_of_audit_append`。
- 但**「Rust state crate ⊨ Lean 模型」的机器证明仍未做**——目前是「同一套数据结构/操作的忠实镜像」关系（构造性对应），不是 Aeneas 自动抽取的等价证明。这是真正未闭合的一步。

## 五、下一步方向（未决）

1. **补自动化精化**：等网络/工具链就绪时，用 Aeneas 对 `state` crate 做 `Rust ⊨ Lean` 的等价证明（`KernelState.lean` 就是现成的 spec 目标）。
2. **继续内核特性**：更丰富的 IPC（消息对象/多端点协议）、文件系统、驱动域。
3. **快照落内存**：当前 Snapshot 只存逻辑状态（预算+能力），未做内存级快照。

---

*生成于 2026-12-14；形式精化部分更新于同日（手动 Lean 模型 `KernelState.lean`）。*

# 三层验证的突变评估（mutation evaluation）

> 目标：量化「三层验证」各自的覆盖面与盲区，作为 FSE 论文评估部分的核心素材。
> 方法：向 `microkernel/state/src/lib.rs` 注入 6 个种子 bug（突变体），分别看
> L1（Lean 形式证明）/ L2（proptest）/ L3（运行时校验）能不能抓到。
> 日期：2026-12-14。工具链：`nightly-x86_64-pc-windows-gnu` + MinGW；Lean 4.36.0。

## 一、结果矩阵

| 突变体 | 注入的 bug | 目标不变量 | L1 Lean（模型） | L2 proptest | L3 运行时校验 |
|---|---|---|---|---|---|
| M1_budget_spent | `charge` 扣预算但不累加 `spent` | 预算守恒 | ✗ 失明 | ✓ 抓 | ✓（同 `check_invariants`）|
| M2_copy_total_caps | `copy` 忘了 `total_caps += 1` | 能力守恒 | ✗ 失明 | ✓ 抓 | ✓ |
| M3_revoke_total_caps | `revoke` 忘了 `total_caps -= 1` | 能力守恒 | ✗ 失明 | ✓ 抓 | ✓ |
| M4_audit_checksum | `audit_append` 忘了更新校验和 | 审计 append-only | ✗ 失明 | ✓ 抓 | ✓ |
| M5_grant_rollback | `grant` 失败时不回滚，cap 凭空消失 | 能力守恒 | ✗ 失明 | ✓ 抓（0.14s，稀有路径）| ✓ |
| M6_audit_selfconsistent | `append` 与 `recompute` 同时丢掉 `arg` 字段 | 审计 append-only | ✗ 失明 | ✗ 盲区 | ✗ 盲区 |

**实验事实**（可复现，`mutation/run_all.sh`）：
- M1–M5 的 proptest 均 `FAILED`，各自在极短时间（≤0.14s）找到反例。
- M6 的 proptest `ok. 1 passed`——自洽盲区，永远抓不到。
- `lean KernelState.lean`（模型文件未动）照常 `no error`——L1 对全部 6 个 Rust 突变**失明**。

## 二、两个关键发现

### 发现 1：L1 对 Rust 实现完全失明 = 「Rust⊨Lean 未闭合」的量化形态

L1 的 16 条定理证明的是 **`KernelState.lean` 这个模型**，不是 `state` crate 这个 Rust 实现。
两个是**分离的工件**（构造性镜像，非机器等价）。因此无论 Rust 实现里注入什么 bug，
Lean 侧都会照常通过。这不是「证明没写好」，而是**证明的对象根本不是实现**。

→ 这正是 Aeneas/Creusot 那一步（`Rust ⊨ Lean` 的自动等价证明）要补的洞。
这张表把「可证未闭合」从一个抽象陈述变成了**一个架构上必然、且可用 6 个突变体演示的事实**：`KernelState.lean` 无 `import`、是自包含工件，本就读不到 Rust，所以 6 个突变体只改 `state/src/lib.rs` 不改 `.lean`，Lean 照常通过是**同义反复**——它演示「分离工件」这一架构事实，而非判别性地「测出」失明。

### 发现 2：M6 是 L2/L3 的共享盲区，也是唯一只有 L1 能抓的 bug

M6 让「写校验和」和「验校验和」用**同一个错误的公式**（都丢 `arg`），于是
`recompute_checksum() == audit_checksum` 恒真——内部自洽，`check_invariants` 永远返回 true，
proptest 和运行时校验都无从察觉。这是「自洽盲区」（对应「共享装配失明」：装错的东西恰好自洽）。

但 **Lean 模型里 `entry_checksum = op + task + arg`**。若做真正的 `Rust ⊨ Lean` 精化证明，
要求 `recompute_checksum ≡ checksum`，M6 会在这里失败（两函数在 `arg ≠ 0` 的输入上分歧）。

→ **M6 对测试/运行时不可见**（因为它们共享同一个错误公式）。要抓它需要一个**独立规格**——Lean 模型的 `entry_checksum = op + task + arg` 正是这样一个规格，`Rust⊨Lean` 精化是把这规格机械连到实现的那一步。所以「补精化」是抓 M6 的**自然路径**（不是唯一可想象路径——一个独立测试 oracle 也能抓，但正是形式层已就位的那一条）。这给出了「为什么要做 Rust⊨Lean」的正面论据，而不只是「诚实声明缺口」。

## 三、对论文的含义（三层互补，被这张表坐实）

| 层 | 抓到什么 | 抓不到什么 | 成本 |
|---|---|---|---|
| L1 形式证明 | 语义漂移（M6 这类自洽错） | **当前**：Rust 里的任何 bug（因为没连到实现）| 最高（要写/证模型）|
| L2 proptest | 具体记账 bug（M1–M5）| 自洽错（M6）、需要稀有路径的 bug 有概率漏 | 低（随机序列）|
| L3 运行时校验 | 同 L2，且在**真内核**上（能抓 L2 够不到的胶水代码 bug）| 同 L2 | 极低（每 syscall 查一次）|

**核心叙事**：三层互补——形式证明管「语义对不对」，测试/运行时管「实现跑没跑对」；
但这条链现在**断在 Rust⊨Lean**，所以形式证明的价值（抓 M6）还没兑现。补上精化，
三层才真正闭合。这就是论文的 contribution + 评估设计。

## 四、复现方式

```bash
cd D:/Desktop/agent-kernel/mutation
py -3 gen_mutants.py          # 生成 6 个突变体（每个是独立 crate）
bash run_all.sh               # 逐个体跑 proptest（GNU nightly + MinGW）
# L1 失明证据：
/d/lean4/lean-4.36.0-windows/bin/lean.exe ../KernelState.lean   # 模型不动，照常通过
```

## 五、L3 运行时校验的证据（E2，诚实重估）

> 原设想 E2 =「整理 L3 抓到的真实 bug」。翻完内核代码后，结论**相反**，且更诚实、更有信息量。

### L3 的实际部署（[main.rs:120-133](microkernel/kernel/src/main.rs#L120-L133)、[cap.rs:65](microkernel/kernel/src/cap.rs#L65)）
- `check_invariants` = **syscall 8**，**按需**调用，**不是**每 syscall 自动跑。
- task A 机器码里只在 `restore`（syscall 13）**之后**调用**一次**，打印 `'T'`（成立）/ `'F'`（违反）。

**基线复现（2026-12-14 QEMU 实测）**：真内核经完整生命周期（create → copy → snapshot → send×8 → restore → check_invariants）后，串口输出：

```
[A][A][A][A][A][A][A][A]T!
```

即 task A 发 8 条 'A'（预算 8→0）、restore 回滚预算、`check_invariants` 返回 **`'T'`**（三不变量在真内核里成立）。这证实：①工件仍可构建运行；②L3 在真内核上确为**确认性**（返回 true，非抓 bug）。

### 开发史真实 bug × 实际捕获者

| 真实 bug | 实际捕获者 | 在三不变量范围内？ |
|---|---|---|
| iretq 五值弹出 → #GP err=0x30 | CPU 通用保护故障 | ✗ 上下文切换 |
| 内核 PIE 映射错 → 三重故障 | CPU triple fault | ✗ 分页 |
| heap `PageAlreadyMapped` | Rust panic（mapper）| ✗ 分页 |
| restore 下溢 | panic/崩溃（非静默违反）| ✓ 记账，但崩在 check 之前 |
| edition2024 `static_mut_refs` | rustc 编译错 | ✗ |
| Lean `List.get?` / Nat 减法 | lean 编译/证明失败 | ✗ 模型 |

### 三个诚实结论

1. **L3 是「确认性」的**：开发全程 `check_invariants` 从未被触发，抓到 **0 个真实 bug**（工作 demo 始终 `'T'`）。
2. 真实 bug 要么**在三条不变量范围之外**（上下文切换/分页——`check_invariants` 只查预算/能力/审计），要么（restore 下溢）**以 panic 而非静默违反显现**，崩在 check 之前。
3. L3 相对 L2 的**独特价值**是「跑在真内核上」：能覆盖 L2 够不到的**胶水代码**（`cap.rs` 的 `static mut` 包装、syscall 参数编组 `grant(caller, arg2, arg1)`、`send` 成功后 `task::wake`）。但这个价值在本项目**尚未被任何 bug 兑现**。

### 让 L3 价值可证伪的下一步 → 已被 §六证伪
原设想「注入胶水层 bug 证明 L3≠L2」**不成立**：结构分析（§六）表明胶水层按构造无法承载记账 bug，L3 的边际验证价值低。

## 六、E2′ 结构发现：L3 与 L2 高度冗余

翻完 [cap.rs](microkernel/kernel/src/cap.rs)（68 行）与 [main.rs](microkernel/kernel/src/main.rs) 的 syscall 参数编组后，有三个结构性结论：

1. **胶水层按构造安全**。`cap.rs` 只做两件事：①把 `state::KernelState` 包成 `static mut` 并转发 8 个公开方法；②`send` 成功时 `task::wake(ep)`。而**每个 state 方法都单独保持不变量**（Lean 16 定理、8/8 操作证明）。⇒ 胶水层的**任何组合调用**都保持不变量——不是靠 L3 抓，是**按构造**成立。

2. **不变量 1、2 是全局和；不变量 3 是自洽校验和**。`budget_ok`=sum(全任务预算)+spent、`cap_ok`=total_caps==全任务能力数之和，对「账记到谁头上」无感；`audit_ok` 只比对重算校验和与存储值、不校验归属（机理同 M6 自洽盲区）。⇒「把任务 A 的账记到任务 B 头上」全局仍守恒，L2/L3 看不到；L1 看不到的主因是**证的是分离模型**（精化缺口），而非「全局形状」。

3. **⇒ L3 与 L2 高度冗余**。两者跑的是**同一个 `check_invariants()` 查同一个状态**；L3 只多覆盖那层（按构造安全的）胶水。L3 的诚实定位是**部署期 sanity check（纵深防御）**，不是「独立验证层」。

> 这条推翻了「三层互补」的朴素叙事：真正承重的是 **L1（形式）**，L2（proptest）是廉价交叉检查，L3（运行时）边际价值低。见 §八 的最终定位。

## 七、三层成本（E3）

| 层 | 运行成本（实测） | 人力成本 |
|---|---|---|
| L1 Lean | 编译 <1s（16 定理，`lean.exe` 即时返回）| **最高**：写模型 + 16 条机器证明 |
| L2 proptest | **0.08s**（256 用例 × ≤300 操作，release；编译 19.8s 为一次性）| 低：复用 `check_invariants` |
| L3 运行时 | 每 syscall 一次 ≈ O(MAX_TASKS + MAX_TASKS·MAX_CAPS + MAX_AUDIT) = O(136) 运算 | 低 |

结论：三层**运行成本都可忽略**；真正贵的是**人力**（形式证明的编写），不是机器时间。

## 八、最终定位（论文核心论题）

把四个实测结果拼起来，得到的不是「三层互补」的朴素叙事，而是一个**结构性的诚实结论**：

1. **L1 证的是模型、不是实现**（突变评估：对 6 个 Rust 突变全失明）。
2. **L2 与 L3 冗余**（同一个 `check_invariants` 查同一个状态），且共享一个盲区（M6 自洽错）。
3. **唯一没有任何一层能抓的 bug 类 = 自洽语义漂移（M6）**，而它**恰好是 Rust⊨Lean 精化能抓的那一类**。
4. **成本结构**：运行成本可忽略，真正贵的是形式证明的人力。

**论题**：三层验证「互补」成立**当且仅当**形式层被机器连接到实现。当前（手动忠实镜像、无 Rust⊨Lean 机器证明）形式层的独有价值——抓自洽语义漂移——**尚未兑现**；补上精化是让三层闭合的**必要条件**，不是锦上添花。这正是 M6 的正面论据 + E5 的诚实边界。

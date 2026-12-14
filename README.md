# 可证 agent 内核（Provable Agent Kernel）

让 **Agent 成为第一类调度/资源对象**的微内核，走形式方法路线：Lean 语义 → Rust 精化 → 真微内核 → 形式精化。

## 现状一览（诚实）

| 层 | 载体 | 状态 |
|---|---|---|
| L1 形式证明 | `AgentKernel.lean`（5 类型 + 3 不变量）+ `KernelState.lean`（state crate 忠实镜像）| ✅ **16 定理 `no sorry` 无警告，8/8 操作**（create/grant/copy/revoke/send/receive/snapshot/restore）|
| L2 属性测试 | `microkernel/verify/` | ✅ proptest 256 用例 × ≤300 随机操作（0.08s）|
| L3 运行时校验 | `microkernel/kernel/`（syscall 8）| ✅ 真内核里跑通，但**确认性**（开发中抓到 0 真实 bug）|

**真微内核**：ring-3 用户态、int 0x80 syscall（0–13）、阻塞 IPC、能力 grant/copy/revoke、预算、append-only 审计、快照/恢复、每任务独立地址空间（CR3 切换）。

**唯一未闭合的一步**：`Rust state crate ⊨ Lean 模型` 的机器证明**未做**——Aeneas/Charon 被 github 网络 + 工具链堵死，当前是「手动忠实镜像」（构造性对应，非自动抽取的等价证明）。

## 交付物（指向）

- **论文草稿**：[`PAPER.md`](PAPER.md) — 论题「三层互补 ⇔ 形式层连到实现」，M6 是补精化的正面论据
- **评估**：[`EVALUATION.md`](EVALUATION.md) — 突变评估（6 突变体）、L3 确认性、结构分析（L2/L3 冗余）、成本
- **投稿路线图**：[`FSE-OUTLINE.md`](FSE-OUTLINE.md) — E1–E5 证据缺口清单（E1/E2/E3 已闭环，E4 已查，E5 受阻）
- **三层对应**：[`TRACEABILITY.md`](TRACEABILITY.md)
- **L1 语义**：[`AgentKernel.lean`](AgentKernel.lean) · **L1 镜像**：[`KernelState.lean`](KernelState.lean)
- **微内核**：[`microkernel/`](microkernel/)（`state/` 纯状态机 · `kernel/` 真内核 · `verify/` proptest）

## 复现

```bash
# L1：16 定理（应无输出＝通过）
/d/lean4/lean-4.36.0-windows/bin/lean.exe KernelState.lean

# L2：proptest（GNU nightly + MinGW，本机无 MSVC）
export PATH="/d/mingw/mingw64/bin:$HOME/.cargo/bin:$PATH"
cd microkernel/verify && cargo +nightly-x86_64-pc-windows-gnu test --release

# 突变评估（6 突变体 × 逐层抓/漏）
cd mutation && py -3 gen_mutants.py && bash run_all.sh

# L3：真内核（构建 + QEMU，打印 'T' 表示不变量成立）
cd microkernel && cargo +nightly-x86_64-pc-windows-gnu build
```

## 核心结论（一句话）

三层验证「互补」成立**当且仅当**形式层被机器连接到实现；当前（手动镜像）形式层的独有价值——抓「自洽语义漂移」（M6）——尚未兑现，补 Rust⊨Lean 是**必要条件**，不是锦上添花。

---

*2026-12-14。工具链注意：本机无 MSVC/SDK，cargo 一律用 `+nightly-x86_64-pc-windows-gnu` + MinGW；Lean 4.36.0 未加 PATH，调全路径。*

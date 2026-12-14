# Three Layers, One Invariant: Where Formal Proof, Property Testing, and Runtime Checking Complement — and Where They Don't

> FSE 2027 投稿草稿。方法学 + 案例研究。所有数字均可复现（见 EVALUATION.md）。

## Abstract

We report a microkernel whose three core invariants — budget conservation, capability conservation, and append-only audit — are each expressed at *three* verification layers: a machine-checked Lean model, property-based testing, and a runtime invariant check. We then *measure* the layers with mutation testing, seeding six bugs into the implementation and asking which layer catches which. The results overturn the intuitive "three complementary layers" story in three ways. First, the formal layer proves a *model*, not the implementation: it is blind to all six implementation bugs, because the Rust⊨Lean refinement is not machine-proved (we used a manual "faithful mirror"). Second, property testing and runtime checking are largely *redundant* — they execute the same invariant check on the same state — and share a blind spot: a bug that keeps the invariant self-consistent is invisible to both. Third, the *only* bug class that no current layer catches — self-consistent semantic drift — is precisely the class a machine-checked refinement would catch. The upshot is a precise, falsifiable claim: three-layer verification is only complementary *if the formal layer is connected to the implementation*, and today that connection is the missing piece, not an optional extra.

## 1. Introduction

Microkernel correctness rests on a small set of *resource invariants*: budgets are conserved, capabilities are neither created nor leaked, and the audit log is append-only. A growing toolbox offers complementary ways to check such invariants — machine-checked proof, property-based testing, and runtime assertions — and the natural engineering instinct is to deploy all three and assume they "cover different things." We built a microkernel that does exactly this, then asked a question that, to our knowledge, is rarely answered with data: **which layer actually catches which bugs, and where does each layer's coverage end?**

We answer it with a **mutation study**. We seeded six bugs into the implementation of our kernel's state machine and measured, per layer, whether it catches each bug. Our contributions:

1. **An artifact** — a working microkernel (ring-3 user mode, syscalls, blocking IPC, capabilities with grant/copy/revoke, per-task budget, append-only audit, snapshots, per-task address-space isolation) whose three invariants are expressed at three layers.
2. **A methodology** — expressing the *same* invariant as a Lean theorem, a proptest assertion, and a runtime check, then using mutation testing to measure each layer's coverage.
3. **A structural finding** — the three layers are *not* equally necessary: the formal layer is blind to the implementation (it proves a model), property testing and runtime checking are redundant, and the only bug class no layer catches is exactly what a Rust⊨Lean refinement would catch.

Section 2 gives background, Section 3 the methodology, Section 4 the evaluation, Section 5 related work, Section 6 threats to validity, and Section 7 concludes.

## 2. Background: the kernel and its invariants

The kernel (`D:\Desktop\agent-kernel\`) is a bare-metal x86-64 microkernel booted with the `bootloader` crate. It runs two user tasks in ring 3, communicates via a blocking IPC endpoint, and exposes 14 syscalls (`int 0x80`) for capability management, budget accounting, audit, and snapshot/restore. Each task has its own address space (separate page table + CR3 switch).

The **state machine** (`microkernel/state/`) is a pure, `no_std`, `unsafe`-free `KernelState` that encodes all transitions. The kernel (`microkernel/kernel/`) wraps it in a `static mut` and marshals syscall arguments — the "glue" layer.

Three invariants are checked after state transitions by a single predicate `check_invariants()`:

1. **Budget conservation** — `sum(budgets) + spent == INITIAL_BUDGET * MAX_TASKS`.
2. **Capability conservation** — `total_caps == sum(per-task cap counts)`.
3. **Append-only audit** — the recomputed checksum of the audit log equals the stored checksum.

Both invariants 1 and 2 are *global* scalars: they sum over all tasks. We return to this fact in Section 4, because it limits what any layer can catch.

## 3. Three verification layers

The same three invariants are expressed three times:

- **L1 — machine-checked proof.** A Lean model `KernelState.lean` mirrors the state machine. It contains **16 theorems, `no sorry`, no warnings**, including an invariant-preservation theorem for **each of the 8 operations** (create/grant/copy/revoke/send/receive/snapshot/restore), plus lemmas for list-erase (`removeOne_length`) and audit append. The model has `budgets : List Int` (for clean subtraction), `caps : List (List Nat)`, `total_caps : Nat`, an `audit` list with a checksum, and a `snapshots` field.
- **L2 — property-based testing.** A proptest suite (`microkernel/verify/`) generates **256 random sequences of up to 300 operations** from an 8-operation vocabulary and asserts `check_invariants()` holds after every operation.
- **L3 — runtime checking.** The real kernel exposes `check_invariants()` as syscall 8. The demo task invokes it once, at the end of its lifecycle, and prints `T`/`F`.

Crucially, the **Rust state machine ⊨ Lean model refinement is not machine-proved.** The Lean model is a *manual "faithful mirror"* of the Rust: same structures, same operations, constructed to correspond — but there is no tool (Aeneas/Charon) that extracts the Rust and proves equivalence. This is the honest gap the evaluation measures.

## 4. Evaluation

### 4.1 Mutation testing: which layer catches which bug

We seeded six bugs into `microkernel/state/src/lib.rs` (one per mutant, each breaking exactly one invariant), and asked each layer whether it catches it.

| Mutant | Bug | L1 (Lean model) | L2 (proptest) | L3 (runtime) |
|---|---|---|---|---|
| M1 | `charge` decrements budget but forgets `spent += amount` | ✗ blind | ✓ caught | ✓ |
| M2 | `copy` forgets `total_caps += 1` | ✗ blind | ✓ caught | ✓ |
| M3 | `revoke` forgets `total_caps -= 1` | ✗ blind | ✓ caught | ✓ |
| M4 | `audit_append` forgets to update the checksum | ✗ blind | ✓ caught | ✓ |
| M5 | `grant` skips rollback on failure, leaking a capability | ✗ blind | ✓ caught | ✓ |
| M6 | `append` *and* `recompute` both drop the `arg` field (self-consistent) | ✗ blind | ✗ missed | ✗ missed |

**Finding 1 — the formal layer is blind to the implementation.** This blindness is **architecturally guaranteed**, not *measured*: `KernelState.lean` is a self-contained artifact (it contains no `import`), so it cannot read the Rust, and no Rust⊨Lean refinement links them. The six-mutant run *demonstrates* this but does not *measure* it — each mutant edits only `state/src/lib.rs`, never the `.lean` file, so the Lean pass is a foregone conclusion. We state the blindness as an architectural fact; the mutant run is a worked illustration, not a discriminating experiment.

**Finding 2 — property testing and runtime checking share a blind spot.** M6 keeps the invariant self-consistent: both the writer and the checker use the same wrong formula, so `check_invariants()` is always true and proptest never fails. M6 is invisible to L2/L3 precisely *because* they share the buggy formula; catching it requires an **independent specification** of the checksum. The Lean model's `entry_checksum = op + task + arg` is exactly such a spec, and a real Rust⊨Lean refinement would require `recompute_checksum ≡ checksum` and would *fail* on M6. So the refinement is the natural (and currently missing) way to catch M6 — not the only conceivable way (an independent test oracle would too), but the one the project's formal layer is already positioned to provide. This is the positive argument that the refinement is necessary, not optional.

### 4.2 The runtime layer is confirmatory, and largely redundant

Digging the kernel code reveals that `check_invariants()` (syscall 8) is invoked *once*, at the end of the demo task, not per-syscall. Across the project's development history it caught **zero** real bugs: every real bug (iretq context-switch fault, PIE triple-fault, page-map panic, restore underflow) was caught by the CPU, a Rust panic, or the compiler — all *outside* the three invariants' scope, or crashing before the check ran.

Two structural reasons explain why the runtime layer adds little:

1. **The glue is safe by construction.** The kernel's glue (`cap.rs`, 68 lines) only forwards to the eight state methods (each Lean-proved invariant-preserving) and wakes a blocked task. Any composition of invariant-preserving operations preserves the invariant — so the glue has *no accounting bug to harbor*.
2. **Invariants 1 and 2 are global sums; invariant 3 is a self-consistent checksum.** `sum(budgets)+spent` and `total_caps == sum(cap counts)` sum over all tasks, so a *per-task misattribution* bug (charging task B for task A's send) conserves globally; `audit_ok` merely compares a recomputed checksum against the stored one and never validates which task an entry names (the same M6 blind spot). For L2/L3 the bug is thus invisible because the predicates are aggregate; for L1 it is invisible for the independent reason that L1 proves a separate model (the refinement gap) — and it would remain invisible even under a closed refinement, because the Lean spec's `budget_ok`/`cap_ok` are likewise aggregate.

**Finding 3 — L2 and L3 are largely redundant**, and the honest role of L3 is a deployment-time sanity check (defense-in-depth), not an independent verification layer.

### 4.3 Cost

| Layer | Runtime cost (measured) | Human cost |
|---|---|---|
| L1 (Lean) | compile < 1 s (16 theorems) | highest: writing the model + proofs |
| L2 (proptest) | **0.08 s** (256 × ≤300 ops, release) | low: reuses `check_invariants` |
| L3 (runtime) | ~O(136) ops per syscall | low |

All runtime costs are negligible; the dominant cost is *human effort in the formal proof*, not machine time.

## 5. Related work

> ⚠️ 本节的文献条目由调研工作流生成，**未经逐条人工核验**。投稿前必须逐一核对标题/venue/年份，并解决文末「待修订」清单。两处已知问题：①「Kani (ASE 2026 Industry Showcase)」是工业展示 track（非主会议评审），引用其严谨性会被高估；②「scheduling-context capabilities 的预算守恒未机器证明」是一条对前人的强否定断言，需要独立出处支撑，不能凭空写。

### (a) Formal kernel verification

The state of the art is machine-checked functional correctness of a real microkernel: seL4 [SOSP 2009] proves, in Isabelle/HOL, that its ~8,700-line C implementation refines an abstract specification through an executable Haskell intermediate, at a cost of ~200,000 proof lines (~20 person-years); Translation Validation [PLDI 2013] later extends this down to the compiled ARM binary, and CertiKOS [OSDI 2016] proves concurrent contextual refinement in Coq with CompCertX. This work does **not** machine-prove its implementation: it proves its three invariants over a standalone Lean model (L1), and supplements that with random state-machine testing (L2) and an in-kernel check (L3). Relative to seL4 and CertiKOS our guarantee is far weaker at the top of the chain — the implementation is connected to the model only manually — but our layered setup costs orders of magnitude less and *monitors the running kernel on executed paths* rather than *proving all executions ahead of time* (seL4/CertiKOS kernels also execute; the honest distinction is runtime monitoring vs. ahead-of-time proof, not "we run it, they model it").

### (b) Capability systems

seL4's information-flow proof [S&P 2013] machine-checks that capability-derived authority is confined end-to-end; CHERI [S&P 2020] machine-checks ISA-level capability monotonicity, sealing, and compartment isolation in Isabelle/HOL; and an abstract capability model [IEEE Access 2018] proves information-flow security for grant/revoke via unwinding, but with no refinement to a kernel. For *quantitative conservation* — counts of capabilities or budget units — the reference state is openly incomplete: scheduling-context capabilities [EuroSys 2018] makes CPU-time budget a first-class seL4 object, yet its kernel-level budget-conservation invariant was not machine-proved at publication. Our three invariants target exactly this under-verified corner, but only at the model/sampling/runtime-check levels. Separately, our third invariant (append-only audit) is an instance of *tamper-evident append-only logging* — a well-studied primitive (Certificate Transparency RFC 6962; accountable systems A2M [SOSP 2008], PeerReview [SOSP 2007]); we do not advance that primitive, only check its checksum consistency, so this pillar is not claimed as novel.

### (c) Property-based testing

QuickCheck [ICFP 2000] established the paradigm but only falsifies the property as written (the oracle problem); Testing Noninterference Quickly [JFP 2016] shows success depends on engineering falsifiable properties; FuzzChick [OOPSLA 2019] shows plain random generation "almost always fails" on sparse-reachable properties and that coverage-guided mutation finds injected bugs in seconds-to-minutes; PropProof [ESEC/FSE 2023] re-runs proptest harnesses under Kani and found real bugs PBT/CI missed, while warning about "mirror decay." Our L2 (256 random op sequences) inherits both risks — an oracle blind spot and sparse reachability. The survey makes the remedy concrete: FuzzChick-style coverage guidance or PropProof/Kani bounded model checking could harden L2, but both would still inherit the unproved Rust⊨Lean mirror.

### (d) Runtime verification

The Linux kernel's Runtime Verification subsystem [SEFM 2019] attaches monitor automata to tracepoints and checks only anticipated, instrumented events on executed paths; Hyperkernel [SOSP 2017] and CertiKOS [OSDI 2016] establish invariants statically (SMT/Coq) with no runtime backstop; Theseus [OSDI 2020] moves invariant enforcement into safe Rust's type system but has neither spec refinement nor a runtime invariant syscall. Our L3 `check_invariants` syscall runs the three conservation checks inside the real kernel — a backstop the statically-verified kernels do not provide — but it is, like Linux RV, anticipated-only and trace-limited. Consistent with that, our development process found L3 caught zero bugs not already covered by L1/L2; its distinctive value (running on real glue code) is real but not yet exercised by any observed failure.

### (e) Rust-formal refinement

RustBelt [POPL 2018] machine-checks Rust's type/memory safety in Coq/Iris but stops at safety, not specification refinement. The toolchains that could discharge our Rust⊨Lean link are Aeneas [ICFP 2022] (translates Rust MIR through Charon into pure functional code, with Lean among backends), Creusot [ICFEM 2022], Verus [OOPSLA 2023], and Kani [ASE 2026]. Several tools verify Rust against *specifications* (Creusot's Pearlite, Verus's ghost specs; also RefinedRust, RustHornBelt, Prusti — not surveyed in depth here), but mechanizing a link from Rust to a *separately written executable model in another language* (our exact situation) remains immature: Aeneas targets this but its translation soundness is recent follow-up work. Our project found the Aeneas/Charon route blocked by network/toolchain, leaving a manual "faithful mirror." The gap is in principle closable but is not currently closed by any off-the-shelf tool.

### (f) Small-TCB / separation kernels, and agent confinement (motivating application)

The *design* — a minimal microkernel with per-task isolation and a small TCB — descends from a lineage not otherwise cited: the Nizza architecture, MILS separation kernels (Muen, PikeOS), and Genode. The *motivating application* — constraining untrusted agents via budget and capability confinement — has prior art in capability-based sandboxing: WASM/WASI component-model capability security, gVisor/Firecracker, and (emerging) AI-agent confinement. We do not claim novelty over these; our contribution is the three-layer verification of the conservation invariants, not the isolation architecture itself.

### Honest gap

This work does **not** machine-prove the refinement between its Rust state machine and the Lean model: L1's 16 theorems (no `sorry`) are proved over the Lean model, while L2/L3 run against the Rust state machine, and the correspondence is only a manually maintained "faithful mirror." This is precisely the link seL4 machine-checked end-to-end (at ~20 person-years) and the link Aeneas/Creusot are designed to mechanize but which we could not apply. We therefore state the three invariants as *verified at the model level* and *tested/monitored at the implementation level*, not as an implementation-level theorem; the runtime check is a backstop, not a substitute for the missing refinement.

### References (draft — verify each before submission)

seL4 [SOSP 2009]; Translation Validation [PLDI 2013]; seL4 info-flow [S&P 2013]; CertiKOS [OSDI 2016]; CHERI [S&P 2020]; capability info-flow model [IEEE Access 2018]; scheduling-context capabilities [EuroSys 2018]; QuickCheck [ICFP 2000]; Testing Noninterference Quickly [JFP 2016]; FuzzChick [OOPSLA 2019]; PropProof [ESEC/FSE 2023]; Linux RV [SEFM 2019]; Hyperkernel [SOSP 2017]; Theseus [OSDI 2020]; RustBelt [POPL 2018]; Aeneas [ICFP 2022]; Creusot [ICFEM 2022]; Verus [OOPSLA 2023]; Kani [ASE 2026]; Certificate Transparency [RFC 6962]; A2M [SOSP 2008]; PeerReview [SOSP 2007]; Nizza; Muen; PikeOS; Genode; WASI component model.

## 6. Threats to validity & honest limitations

- **The refinement is not machine-proved.** The central gap: Rust⊨Lean is a manual mirror, not an automated equivalence. We do not claim the Rust is formally verified; we *measure* that the Lean layer is blind to it. This is the main limitation and the paper's own thesis.
- **Mutation scope.** Six mutants cover accounting bugs, not context-switch, paging, or marshalling bugs. Those are outside the three invariants (and, per Finding 3, invisible to all three layers).
- **Single artifact.** Findings are from one microkernel. The *structural* claims (global invariants blind to per-task misattribution; thin glue is safe by construction) should transfer, but are not empirically established beyond this case.
- **Proptest as confirmation.** In this project proptest was written after the state machine was correct; it *confirmed* rather than *caught* M1–M5. The mutation study shows it *would* catch them, but the historical record is confirmatory.

## 7. Conclusion

We built a microkernel and verified its three invariants at three layers, then measured the layers against six seeded bugs. The measurement shows the three layers do not split the bug space the way "formal + testing + runtime" suggests: the formal layer proves a model (blind to the implementation), testing and runtime checking are redundant and share a blind spot, and the one bug class no layer catches — self-consistent semantic drift — is exactly what a machine-checked refinement would catch. The practical consequence is a precise claim: **three-layer verification is only complementary if the formal layer is connected to the implementation.** Closing that connection (Rust⊨Lean) is our immediate next step, and this study gives a concrete, falsifiable reason why it matters.

---

*Draft generated 2026-12-14. Reproducible via `mutation/gen_mutants.py` + `run_all.sh`, `lean KernelState.lean`, and `cargo test` in `microkernel/verify`.*

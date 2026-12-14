#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""生成 state crate 的突变体（mutation testing）。

每个突变体 = base lib.rs 上的一次精确删除/替换，注入一个种子 bug，
目标是破坏三不变量（预算守恒 / 能力守恒 / 审计 append-only）之一。
每个突变体是一个独立 crate（package name 仍为 "state"），自带同一份 proptest。
"""
import os
import shutil

BASE = os.path.normpath(os.path.join(os.path.dirname(__file__), "..", "microkernel", "state"))
HERE = os.path.dirname(__file__)
TEST_SRC = os.path.normpath(os.path.join(os.path.dirname(__file__), "..", "microkernel", "verify", "tests", "invariants.rs"))

# 每个突变体：(目录名, [(old, new), ...])。old 必须唯一出现一次。
MUTATIONS = [
    ("M1_budget_spent", [
        # charge 忘了累计 spent：扣了预算但不记账，sum(budgets)+spent 少 1
        ("        self.budgets[task] -= amount;\n        self.spent += amount;\n",
         "        self.budgets[task] -= amount;\n"),
    ]),
    ("M2_copy_total_caps", [
        # copy 忘了 total_caps += 1：能力数之和 > total_caps
        ("        let ok = self.task_caps[dst].add(cap_id);\n        if ok {\n            self.total_caps += 1;\n            self.audit_append(9, task as u64, cap_id);\n        }\n        ok",
         "        let ok = self.task_caps[dst].add(cap_id);\n        if ok {\n            self.audit_append(9, task as u64, cap_id);\n        }\n        ok"),
    ]),
    ("M3_revoke_total_caps", [
        # revoke 忘了 total_caps -= 1：能力数之和 < total_caps
        ("        let ok = self.task_caps[target].remove(cap_id);\n        if ok {\n            self.total_caps -= 1;\n            self.audit_append(10, target as u64, cap_id);\n        }",
         "        let ok = self.task_caps[target].remove(cap_id);\n        if ok {\n            self.audit_append(10, target as u64, cap_id);\n        }"),
    ]),
    ("M4_audit_checksum", [
        # audit_append 忘了更新校验和：recompute_checksum != audit_checksum
        ("            self.audit_count += 1;\n            self.audit_checksum = self\n                .audit_checksum\n                .wrapping_add(op)\n                .wrapping_add(task)\n                .wrapping_add(arg);",
         "            self.audit_count += 1;"),
    ]),
    ("M5_grant_rollback", [
        # grant 失败时不回滚：cap 从源丢失、dst 未获，sum(caps) 少 1
        ("        } else {\n            self.task_caps[task].add(cap_id); // 回滚\n        }",
         "        } else {\n        }"),
    ]),
    ("M6_audit_selfconsistent", [
        # 自洽盲区：append 与 recompute 同时丢掉 arg 字段，校验和仍然一致
        # => check_invariants 恒真，proptest / 运行时校验都抓不到
        ("                .wrapping_add(op)\n                .wrapping_add(task)\n                .wrapping_add(arg);",
         "                .wrapping_add(op)\n                .wrapping_add(task);"),
        ("            h = h.wrapping_add(e.op).wrapping_add(e.task).wrapping_add(e.arg);",
         "            h = h.wrapping_add(e.op).wrapping_add(e.task);"),
    ]),
]

CARGO_TOML = """[package]
name = "state"
version = "0.1.0"
edition = "2021"

[lib]

[dev-dependencies]
proptest = "1"
"""


def main():
    with open(os.path.join(BASE, "src", "lib.rs"), encoding="utf-8") as f:
        base = f.read()
    with open(TEST_SRC, encoding="utf-8") as f:
        test = f.read()

    for name, subs in MUTATIONS:
        text = base
        for old, new in subs:
            n = text.count(old)
            if n != 1:
                raise SystemExit(f"[{name}] 锚串未唯一命中 (count={n}): {old[:60]!r}")
            text = text.replace(old, new)
        if text == base:
            raise SystemExit(f"[{name}] 突变后与 base 完全一致，接线错误")

        d = os.path.join(HERE, name)
        os.makedirs(os.path.join(d, "src"), exist_ok=True)
        os.makedirs(os.path.join(d, "tests"), exist_ok=True)
        with open(os.path.join(d, "Cargo.toml"), "w", encoding="utf-8") as f:
            f.write(CARGO_TOML)
        with open(os.path.join(d, "src", "lib.rs"), "w", encoding="utf-8") as f:
            f.write(text)
        with open(os.path.join(d, "tests", "invariants.rs"), "w", encoding="utf-8") as f:
            f.write(test)
        print(f"OK {name}")

    print(f"\n生成 {len(MUTATIONS)} 个突变体")


if __name__ == "__main__":
    main()

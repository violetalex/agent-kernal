#!/usr/bin/env bash
# 对每个突变体跑 proptest，输出紧凑的 抓/漏 结果。
# 用 GNU nightly 工具链（项目内核即用此链），MinGW 提供链接器。
cd "$(dirname "$0")"
export PATH="/d/mingw/mingw64/bin:$HOME/.cargo/bin:$PATH"

for d in M1_budget_spent M2_copy_total_caps M3_revoke_total_caps \
         M4_audit_checksum M5_grant_rollback M6_audit_selfconsistent; do
  echo "=== $d ==="
  (cd "$d" && cargo +nightly-x86_64-pc-windows-gnu test 2>&1 | grep -E 'test result' | head -n 3)
  echo
done

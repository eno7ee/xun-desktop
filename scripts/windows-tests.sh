#!/usr/bin/env bash
set -euo pipefail

# 同一 feature 图，分开记录编译和执行；成功测试的早退提示不计作内核覆盖。
packages=(-p xrz-core -p xrz-sysproxy -p xrz-model -p xrz-app)
SECONDS=0
cargo nextest run --locked "${packages[@]}" --no-run --cargo-message-format json-render-diagnostics |
  python3 -c '
import json, os, sys
fresh = rebuilt = 0
for message in map(json.loads, sys.stdin.buffer):
    if message["reason"] == "compiler-artifact":
        if message["fresh"]:
            fresh += 1
        else:
            rebuilt += 1
exact = os.environ.get("CACHE_HIT") or "false"
print(f"Windows rust-cache: exact={exact}, fresh={fresh}, rebuilt={rebuilt}")
if exact == "true" and not fresh and rebuilt:
    print("::warning::Exact cache hit but Cargo rebuilt all artifacts", file=sys.stderr)
' | tee -a "$GITHUB_STEP_SUMMARY"
echo "- MSVC 编译：${SECONDS}s" >> "$GITHUB_STEP_SUMMARY"
SECONDS=0
log=$(mktemp)
trap 'rm -f "$log"' EXIT
status=0
cargo nextest run --locked "${packages[@]}" --no-fail-fast --success-output final 2>&1 | tee "$log" || {
  codes=("${PIPESTATUS[@]}")
  status=${codes[0]}
  if [[ $status -eq 0 ]]; then status=${codes[1]}; fi
}
{
  echo "- 常规测试：${SECONDS}s"
  echo "- 下列为常规测试中显式 SKIP 的提示；固定内核另跑独立契约和节点切换。"
  awk '/SKIP:/ { print "    " $0; count++ } END { print "提示数：" count+0 }' "$log"
  if [[ $status -ne 0 ]]; then
    echo "- 失败诊断（仅测试名与统计，原始日志见步骤输出）："
    awk '
      {
        gsub(/\033\[[0-9;]*[A-Za-z]/, "")
        sub(/[[:space:]]+$/, "")
        kind = $1
        if (!sub(/^[[:space:]]*(FAIL|Summary)[[:space:]]+\[[[:space:]]*[0-9.]+s\][[:space:]]+/, "")) next
      }
      kind == "FAIL" {
        sub(/^\([0-9]+\/[0-9]+\)[[:space:]]+/, "")
        if (NF != 2 || $1 !~ /^[A-Za-z0-9_.:-]+$/ || $2 !~ /^[A-Za-z_][A-Za-z0-9_:]*$/) next
        if (!seen[$0]++) print "    " $2
        failed++
      }
      kind == "Summary" && /^[0-9]+(\/[0-9]+)? tests? run: ([0-9]+ (passed|failed|skipped)(, )?)+$/ {
        print "    " $0
        summarized++
      }
      END {
        if (!failed) print "    未解析到失败测试名，请查看步骤输出"
        if (!summarized) print "    未解析到测试统计，请查看步骤输出"
      }
    ' "$log"
  fi
} >> "$GITHUB_STEP_SUMMARY"
exit "$status"

#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
#
# WSL2 CI 测试入口：把仓库复制到 WSL 的 ext4 文件系统（避免 /mnt 9p 拖慢
# Cargo 构建），设置交叉编译环境，并把 PE 产物交给 interop 在真实 Windows
# 上运行。由 .github/workflows/wsl2.yml 以 root 调用。
set -euxo pipefail

repo_src="${1:?repo source path required}"
stage_dir="${2:?windows-visible stage dir required}"
shift 2

# --scoped 与 WSL2_TEST_SCOPED=1/true 都表示定向模式。空参数必须在复制仓库和
# 自动发现之前跳过，不能跑完全部 WSL2 测试。环境变量只在本进程内生效，
# workflow 须把 --scoped 作为参数传入，不能依赖 WSLENV。
scoped=0
scoped_env=$(printf '%s' "${WSL2_TEST_SCOPED:-}" | tr '[:upper:]' '[:lower:]')
if [ "$scoped_env" = "1" ] || [ "$scoped_env" = "true" ]; then
  scoped=1
fi
cargo_args=()
for arg in "$@"; do
  if [ "$arg" = "--scoped" ]; then
    scoped=1
  else
    cargo_args+=("$arg")
  fi
done
if [ "$scoped" -eq 1 ] && [ "${#cargo_args[@]}" -eq 0 ]; then
  echo "定向模式下没有 WSL2 测试目标，跳过"
  exit 0
fi

export PATH="/root/.cargo/bin:/usr/lib/llvm-21/bin:$PATH"
export LLVM_CONFIG_PATH=/usr/bin/llvm-config-21
export LLVM_SYS_211_PREFIX=/usr/lib/llvm-21
export OLLVM_TEST_TOOLCHAIN=1.92.0
export OLLVM_TEST_WSL2=1
export OLLVM_TEST_WINDOWS_RUNNER=interop
export OLLVM_TEST_WINDOWS_STAGE_DIR="$stage_dir"
export OLLVM_TEST_TARGET=x86_64-pc-windows-gnu

work_dir=/root/albedollvm
rm -rf "$work_dir"
mkdir -p "$work_dir"
tar -C "$repo_src" --exclude=target --exclude=.git -cf - . | tar -C "$work_dir" -xf -
cd "$work_dir"

# 参数为空时自动发现全部 WSL2 交叉测试目标，避免在 workflow 中重复维护列表；
# 也可显式传入 --test <name> 只跑子集。--scoped 已在上方剥离，不会传给 cargo。
if [ "${#cargo_args[@]}" -eq 0 ]; then
  mapfile -t wsl2_tests < <(
    cargo metadata --no-deps --format-version 1 --locked |
      python3 -c '
import json
import sys

metadata = json.load(sys.stdin)
for package in metadata["packages"]:
    for target in package["targets"]:
        if "test" in target["kind"] and "_cargo_cross_windows_wsl2_" in target["name"]:
            print(target["name"])
'
  )
  for test_name in "${wsl2_tests[@]}"; do
    cargo_args+=(--test "$test_name")
  done
fi

cargo test --no-default-features --features llvm21 --locked "${cargo_args[@]}"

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

# 参数为 cargo test 的目标选择（例如 --test <name>）。
cargo test --no-default-features --features llvm21 --locked "$@"

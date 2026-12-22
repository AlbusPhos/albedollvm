#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
#
# WSL2 CI 探测：在 WSL 内交叉编译 Windows GNU 产物，并通过 interop 交给真实
# Windows 运行。由 .github/workflows/wsl2-probe.yml 以 root 调用，仅用于验证
# WSL2 可用性与路径 / 输出捕获行为，不参与正式测试矩阵。
set -euxo pipefail

workspace="${1:?workspace path required}"

uname -a
test -e /proc/sys/fs/binfmt_misc/WSLInterop
cmd.exe /c "echo INTEROP_OK"

apt-get update
DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
  gcc-mingw-w64-x86-64

x86_64-w64-mingw32-gcc \
  "$workspace/wsl2_probe_hello.c" \
  -o "$workspace/wsl2_probe_hello.exe"

win_exe="$(wslpath -w "$workspace/wsl2_probe_hello.exe")"
cmd.exe /c "$win_exe"

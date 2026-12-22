#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
#
# WSL2 CI 依赖安装：在 Ubuntu 24.04 WSL2 内安装与插件匹配的 LLVM 21、
# MinGW-w64 交叉工具链以及 Rust 1.92.0 + rust-src。由 .github/workflows/wsl2.yml
# 以 root 调用；仅用于 CI，不面向普通用户环境。
set -euxo pipefail

export DEBIAN_FRONTEND=noninteractive

apt-get update
apt-get install -y --no-install-recommends \
  build-essential \
  ca-certificates \
  curl \
  python3 \
  wget \
  gnupg \
  lsb-release \
  software-properties-common \
  gcc-mingw-w64-x86-64 \
  g++-mingw-w64-x86-64

# apt.llvm.org 提供 LLVM 21 ~ 23 的 Ubuntu 包。
wget -qO- https://apt.llvm.org/llvm.sh | bash -s -- 21
apt-get install -y --no-install-recommends llvm-21-dev clang-21

export PATH="/root/.cargo/bin:$PATH"
if ! command -v rustup >/dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
    sh -s -- -y --profile minimal --default-toolchain 1.92.0 --component rust-src
fi
rustup toolchain install 1.92.0 --profile minimal --component rust-src
rustup default 1.92.0

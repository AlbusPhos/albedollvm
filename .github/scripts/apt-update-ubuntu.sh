#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
#
# CI 只安装 Ubuntu 官方源中的包；先停用 runner 镜像预置的非 Ubuntu 源，避免其
# 偶发 403（如 packages.microsoft.com）导致 apt-get update 以 100 退出。
set -euo pipefail

shopt -s nullglob
for src in /etc/apt/sources.list.d/*.list /etc/apt/sources.list.d/*.sources; do
  if grep -qiE 'ubuntu\.com|canonical\.com' "$src"; then
    continue
  fi
  mv "$src" "$src.disabled"
done

apt-get update

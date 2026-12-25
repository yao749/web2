#!/usr/bin/env bash
# 在目标 Linux 业务机手动执行；默认仅放行 SSH、HTTP、HTTPS。
# 不用脚本自动开放 3306/9000/2375/9005，不自动覆盖既有规则。
set -euo pipefail
if [[ "${1:-}" != "--apply" ]]; then
  echo "用法: sudo bash deploy/ufw-web2.sh --apply"
  echo "将执行: ufw allow 22/tcp; ufw allow 80/tcp; ufw allow 443/tcp; ufw enable"
  exit 0
fi
if ! command -v ufw >/dev/null 2>&1; then
  echo "未安装 ufw，请先安装或使用云平台安全组配置。" >&2
  exit 1
fi
ufw allow 22/tcp
ufw allow 80/tcp
ufw allow 443/tcp
ufw enable
ufw status verbose

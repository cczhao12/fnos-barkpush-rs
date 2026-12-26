#!/usr/bin/env bash
# 开发调试：在 Linux 上直接跑（默认 18317 端口，数据放 .devdata）
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PORT="${PORT:-18317}"
DATA="${DATA:-${ROOT}/.devdata}"
mkdir -p "${DATA}"
cargo build --release
TRIM_PKGVAR="${DATA}" TRIM_APPDEST="${ROOT}/fpk/app" BARKPUSH_WWW="${ROOT}/fpk/app/www" \
TRIM_SERVICE_PORT="${PORT}" TRIM_APPVER="dev" BARKPUSH_DEBUG=1 \
    exec "${ROOT}/target/release/barkpush"

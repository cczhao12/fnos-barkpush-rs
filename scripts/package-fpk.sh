#!/usr/bin/env bash
# 打包 BarkPush Rust 版 fpk（自 3.0.0 起只维护并默认打正式包 barkpush 端口 8317，-rs 隔离包已停用）
# 用法：bash scripts/package-fpk.sh <已编译的二进制路径> [版本号，默认自动取 fpk/manifest 的 version]
# 环境变量（一般无需设置）：
#   APP_NAME     默认 barkpush（唯一正式包）；SERVICE_PORT 默认 8317
#   FNPACK       fnpack 路径（默认自动找 PATH / .tools/fnpack，找不到则从飞牛官方源下载 1.3.3）
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BIN="${1:?用法: bash scripts/package-fpk.sh <二进制路径> [版本号]}"
DEFAULT_VER="$(sed -n 's/^version[[:space:]]*=[[:space:]]*//p' "${ROOT}/fpk/manifest" | head -n 1 | tr -d ' \r')"
VERSION="${2:-${DEFAULT_VER}}"
APP_NAME="${APP_NAME:-barkpush}"
[ -f "${BIN}" ] || { echo "找不到二进制：${BIN}" >&2; exit 1; }

if [ "${APP_NAME}" = "barkpush" ]; then
    SERVICE_PORT="${SERVICE_PORT:-8317}"
    DISPLAY_NAME="Bark 定时推送"
    ICON_TITLE="Bark 定时推送"
    APP_KEY="barkpush.Application"
else
    SERVICE_PORT="${SERVICE_PORT:-18318}"
    DISPLAY_NAME="Bark 推送（Rust 版）"
    ICON_TITLE="Bark·Rust"
    APP_KEY="${APP_NAME}.Application"
fi

FNPACK_BIN="${FNPACK:-}"
if [ -z "${FNPACK_BIN}" ]; then
    if command -v fnpack >/dev/null 2>&1; then
        FNPACK_BIN="$(command -v fnpack)"
    elif [ -x "${ROOT}/.tools/fnpack" ]; then
        FNPACK_BIN="${ROOT}/.tools/fnpack"
    else
        mkdir -p "${ROOT}/.tools"
        curl -fsSL "https://static2.fnnas.com/fnpack/fnpack-1.3.3-linux-amd64" -o "${ROOT}/.tools/fnpack"
        chmod +x "${ROOT}/.tools/fnpack"
        FNPACK_BIN="${ROOT}/.tools/fnpack"
    fi
fi

STAGE_PARENT="${ROOT}/build/stage"
STAGE="${STAGE_PARENT}/${APP_NAME}"
rm -rf "${STAGE_PARENT}"
mkdir -p "${ROOT}/dist"
mkdir -p "${STAGE_PARENT}"
cp -r "${ROOT}/fpk" "${STAGE}"
find "${STAGE}" -name '.DS_Store' -delete 2>/dev/null || true
mkdir -p "${STAGE}/app/server"
cp "${BIN}" "${STAGE}/app/server/barkpush-linux-amd64"
chmod 755 "${STAGE}/app/server/barkpush-linux-amd64"

# 清理 CR 并赋予脚本可执行权限
find "${STAGE}/cmd" -type f -exec sed -i 's/\r$//' {} +
sed -i -E \
  -e "s/^(appname[[:space:]]*=).*/\1 ${APP_NAME}/" \
  -e "s/^(version[[:space:]]*=).*/\1 ${VERSION}/" \
  -e "s/^(display_name[[:space:]]*=).*/\1 ${DISPLAY_NAME}/" \
  -e "s/^(desktop_applaunchname[[:space:]]*=).*/\1 ${APP_KEY}/" \
  -e "s/^(service_port[[:space:]]*=).*/\1 ${SERVICE_PORT}/" \
  "${STAGE}/manifest"

sed -i "s/__DEFAULT_PORT__/${SERVICE_PORT}/g" "${STAGE}/cmd/main" "${STAGE}/cmd/install_callback"

APP_KEY="${APP_KEY}" ICON_TITLE="${ICON_TITLE}" SERVICE_PORT="${SERVICE_PORT}" python3 - "${STAGE}" <<'PY'
import json, os, sys
stage = sys.argv[1]
uic_path = os.path.join(stage, "app", "ui", "config")
with open(uic_path, encoding="utf-8") as f:
    uic = json.load(f)
urls = uic[".url"]
old_key = next(iter(urls))
cfg = urls.pop(old_key)
cfg["port"] = int(os.environ["SERVICE_PORT"])
cfg["title"] = os.environ["ICON_TITLE"]
urls[os.environ["APP_KEY"]] = cfg
with open(uic_path, "w", encoding="utf-8") as f:
    json.dump(uic, f, ensure_ascii=False, indent=4)

for name in ("privilege", "resource"):
    json.load(open(os.path.join(stage, "config", name), encoding="utf-8"))
for name in ("install", "uninstall"):
    json.load(open(os.path.join(stage, "wizard", name), encoding="utf-8"))
print("打包 JSON 校验通过")
PY

for f in "${STAGE}"/cmd/*; do
    chmod 755 "$f"
    bash -n "$f"
done

SIGN_ARGS=(--nosign)
if [ -n "${FNPACK_KEY:-}" ] && [ -n "${FNPACK_CERT:-}" ]; then
    SIGN_ARGS=(--key "${FNPACK_KEY}" --cert "${FNPACK_CERT}")
fi

(cd "${STAGE_PARENT}" && "${FNPACK_BIN}" build -d "${APP_NAME}" "${SIGN_ARGS[@]}")
FPK_FOUND="$(find "${STAGE_PARENT}" -maxdepth 2 -name '*.fpk' -type f | head -n 1)"
[ -n "${FPK_FOUND}" ] || { echo "fnpack 未生成 .fpk 文件" >&2; exit 1; }

OUT="${ROOT}/dist/${APP_NAME}_${VERSION}_x86.fpk"
mv -f "${FPK_FOUND}" "${OUT}"
echo "生成安装包：${OUT} ($(stat -c %s "${OUT}") 字节)"

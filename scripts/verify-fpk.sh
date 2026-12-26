#!/usr/bin/env bash
# 解包 .fpk 黑盒验收：走真实 cmd/main 生命周期脚本启动、查状态、打接口、停止、确认退出
# 用法：bash scripts/verify-fpk.sh <fpk路径> <期望端口> <期望appname>
set -euo pipefail

FPK="$(readlink -f "${1:?需要 fpk 路径}")"
PORT="${2:?需要端口}"
APP_NAME="${3:-barkpush-rs}"

TMP="$(mktemp -d /tmp/bp-verify-XXXXXX)"
cleanup() {
    if [ -f "${TMP}/pkg/cmd/main" ]; then
        TRIM_APPDEST="${TMP}/pkg" TRIM_PKGVAR="${TMP}/pkg/var" TRIM_PKGETC="${TMP}/pkg/etc" \
            bash "${TMP}/pkg/cmd/main" stop >/dev/null 2>&1 || true
    fi
    rm -rf "${TMP}"
}
trap cleanup EXIT

mkdir -p "${TMP}/pkg"
tar --warning=no-timestamp -xzf "${FPK}" -C "${TMP}/pkg"
[ -f "${TMP}/pkg/app.tgz" ] || { echo "包内缺少 app.tgz"; exit 1; }
tar --warning=no-timestamp -xzf "${TMP}/pkg/app.tgz" -C "${TMP}/pkg"

grep -q "^appname[[:space:]]*=[[:space:]]*${APP_NAME}[[:space:]]*$" "${TMP}/pkg/manifest"
BIN="${TMP}/pkg/server/barkpush-linux-amd64"
[ -x "${BIN}" ] || chmod +x "${BIN}"
if command -v file >/dev/null 2>&1; then
    file "${BIN}" | grep -E 'static-pie|statically linked' >/dev/null || { echo "二进制不是纯静态链接：$(file "${BIN}")"; exit 1; }
fi

# 跑安装回调生成 settings.conf 与初始 config.json
export TRIM_APPDEST="${TMP}/pkg" TRIM_PKGVAR="${TMP}/pkg/var" TRIM_PKGETC="${TMP}/pkg/etc"
export wizard_bark_server="https://api.day.app" wizard_default_key=""
bash "${TMP}/pkg/cmd/install_init"
bash "${TMP}/pkg/cmd/install_callback"
grep -q "^PORT=${PORT}$" "${TMP}/pkg/etc/settings.conf"
[ "$(stat -c %a "${TMP}/pkg/var/config.json")" = "600" ] || { echo "config.json 权限不是 600"; exit 1; }

# 生命周期：启动 + 状态
bash "${TMP}/pkg/cmd/main" start
bash "${TMP}/pkg/cmd/main" status

# 接口与页面验证
curl -fsS "http://127.0.0.1:${PORT}/api/ping" | grep -q '"ok":true'
curl -fsS "http://127.0.0.1:${PORT}/" | grep -qi 'html'
curl -fsS -X POST "http://127.0.0.1:${PORT}/api/tasks" -H 'Content-Type: application/json' \
    -d '{"name":"验收测试","schedule":{"type":"countdown","minutes":5}}' \
    -o "${TMP}/created.json"
python3 - "${TMP}/created.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1], encoding="utf-8"))
assert d.get("ok") is True, d
tasks = d["state"]["tasks"]
assert len(tasks) == 1 and tasks[0]["name"] == "验收测试", d
assert tasks[0]["schedule"]["type"] == "once", d
PY
curl -fsS -X POST "http://127.0.0.1:${PORT}/api/history/clear" >/dev/null

# 停止后 status 必须返回 3
bash "${TMP}/pkg/cmd/main" stop
if bash "${TMP}/pkg/cmd/main" status; then
    echo "停止后 status 仍返回 0（运行中），不符合飞牛约定"
    exit 1
else
    rc=$?
    [ "${rc}" -eq 3 ] || { echo "停止后 status 返回 ${rc}，期望 3"; exit 1; }
fi
echo "FPK 黑盒验收通过：${APP_NAME} 端口 ${PORT}"

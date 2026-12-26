# Bark 定时推送 Rust 版 · 交接书

> 给接手的 Agent：这是 `cczhao12/fnos-barkpush`（Go 版，v2.5.11）的 **Rust 重写仓库**（`cczhao12/fnos-barkpush-rs`）。
> 完整用户协作规矩先看原 Go 交接书（U 盘 `bark推送HANDOVER.md` §1、§13），本文件只写 Rust 版特有事实和已踩坑。

## 1. 当前版本与两种包（最不能装混）

- 版本 `0.1.0`（功能对齐 Go `v2.5.11`），只编 `x86_64`，musl `static-pie` 纯静态链接，`fnpack --nosign` 未签名。
- **`barkpush-rs` 并行隔离包（默认 CI 首包）**：`appname=barkpush-rs`、桌面标题 `Bark·Rust`、入口 key `barkpush-rs.Application`、固定端口 **18318**、独立数据目录 `/vol1/@appdata/barkpush-rs`。**能和现有 Go 版 BarkPush 同时装着，不抢 8317、不共用配置、不会重复推送**（但里面是空配置，要单独建测试任务）。
- **`barkpush` 正式替换包**：`appname=barkpush`、桌面标题 `Bark 定时推送`、入口 key `barkpush.Application`、固定端口 **8317**、数据目录 `/vol1/@appdata/barkpush`，直接覆盖升级老 Go 版并沿用其 `config.json`。
- 安装向导**没有端口输入框**（楠哥明确不喜欢装个应用还要选端口）；端口在 `manifest` `service_port` 写死，`install_callback` 写 `etc/settings.conf` 的 `PORT=`。

## 2. 代码地图与红线

- `src/model.rs`：serde 字段与 Go JSON **完全一致**（`type` 用 `#[serde(rename="type")]` 映射到 `kind`）。`weekdays` 序列化空数组必须是 `[]`；`doms` 空时 `skip_serializing_if` 省略（对齐 Go `omitempty`）；所有 `Vec` 字段有 `null_vec*` 反序列化兜底把 JSON `null` 收为 `[]`。
- `src/schedule.rs`：星期直接用 chrono `num_days_from_monday()`（本来就是 0=周一…6=周日，别再减 1 或加 1）。`monthly` 偏移翻月找候选，`doms` 收敛短月后去重。`prev` 允许 `dt == now`，`next` 必须严格 `dt > now`。
- `src/store.rs`：打开时文件损坏**只在内存用默认配置，不覆盖损坏原文件**；写盘走 `config.json.tmp`（0600）后 `rename`。老版 `default_key` 或非默认 `bark_server` 且 `recipients` 为空时迁移成 `r1` / 「我的 iPhone」。
- `src/push.rs`：30 秒超时（`BARK_TIMEOUT_SECS`），先 POST `/push` 失败回退 GET（query 键按字母序排序，空格编成 `+`，路径段空格编 `%20`），`volume` 只在 `1..=10` 写入 JSON 且是数字；重试延迟参数化传入 `bark_push_retry`，方便单测传 0。
- `src/app.rs`：`run_task` **先把 `last_run` 置为当前时间、`last_result` 置「推送中…」落盘再发请求**，用 `inflight` HashSet 防止同一任务并发重入。注意 Go 原版语义：`disableOnce = (reason == "定时" && type == "once")` **不看推送成功还是失败都会把单次任务收摊成 `finished=true`**，这里保持了原行为。`tick` 三道闸：created > prev 跳过、last_run >= prev 跳过、超 6 小时宽限只记「错过推送时间，已跳过」。
- `src/web.rs`：与 Go 完全一致的 `/api` 路由和返回结构。`apply_map` 忽略 `id/created/last_run/finished` 等服务端字段；`enabled=true` 会把 `finished` 清回 false；`POST /api/run/{id}` 和测试接口即使推送失败也返回 HTTP **200** + `{"ok":false,"message":...}`（前端靠 `d.ok` 提示，别改成 HTTP 500）。静态文件优先读磁盘 `www`（可用 `BARKPUSH_WWW` 指定），找不到时用 `include_dir!(".../fpk/app/www")` 内嵌兜底。
- **前端红线**：`fpk/app/www/` 是从 Go 版原样复制来的原生 HTML/JS/CSS（含飞牛 iOS WKWebView 大量专门适配：16px 字号、`--appvh`、滚轮、乐观更新、setHTML 缓存等）。**不要换 Vue/React，不要随便改结构/类名**。改完 JS 跑 `node --check`。

## 3. 构建、打包与 CI 踩过的坑

1. **musl 链接**：只设 `CC_x86_64_unknown_linux_musl=musl-gcc` 给 ring 编 C，**千万不要设 `CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=musl-gcc`**，否则可能链出依赖 `/lib/ld-musl-x86_64.so.1` 的动态 PIE。用 `file` 确认是 `static-pie linked`。
2. **CRLF 行尾**：Windows 上编辑 `fpk/cmd/*` 或 `*.sh` 容易带 CRLF 让 bash 报 `in\r` 语法错误。仓库已配 `.gitattributes` 强制 `eol=lf`，`package-fpk.sh` 打包时也会 `sed -i 's/\r$//'` 兜底。
3. **fnpack 入口 key 前缀强校验**：官方 `fnpack` 会检查 `app/ui/config` 里 `.url` 的 key **必须以 manifest `appname` 开头**（例如 `barkpush-rs` 对应 `barkpush-rs.Application`，写 `barkpushrs.Application` 会报 `should start with barkpush-rs` 拒绝打包）。
4. **`dist/` 不要整目录清空**：`package-fpk.sh` 连续打并行包和正式包两个包时，只 `rm -rf build/stage` 并 `mkdir -p dist`，别删整个 `dist` 把上一个包删掉。
5. **`cmd/main` 的 `BIN` 与 `status` 返回码**：`app.tgz` 解到 `TRIM_APPDEST` 根下后是 `server/barkpush-linux-amd64`（不带 `app/` 前缀）。`status` 未运行必须 `exit 3`（飞牛靠返回码判断，不是 exit 1）。读 `/proc/<pid>/cmdline` 校验防 PID 复用时把 `2>/dev/null` 放在 `<` 重定向前，避免进程刚退出瞬间报错刷屏。
6. **CI 源替换**：仓库 `.cargo/config.toml` 是 rsproxy 国内镜像，GitHub Actions 在 runner 上会把它临时移走直连 crates.io（不影响 `--locked`）。`Cargo.lock` 必须提交。
7. **跨机工具链**：Windows 本机没装 Rust，编译测试在 Linux 云主机临时目录进行；版本三处同步：`Cargo.toml` `version`、`src/lib.rs` `VERSION`、`fpk/manifest` `version`，CI 里 `package-fpk.sh` 版本参数和 workflow 硬编码的 `0.1.0` 在升版本时一起改（下一步可改成自动从 manifest 读版本，目前沿用显式参数清晰可控）。

## 5. 1.0.0 视觉升级与「桌面图标不显示」事故复盘（重要）

- 事故根因：0.1.0 准备阶段在 `fpk/` 下跑过 `find fpk -type f -exec sed -i 's/\r$//'`，PNG 压缩数据（IDAT）里天然存在 `0D 0A` 字节序列，`0D` 被当换行符删掉后 5 张 PNG 全部 CRC/zlib 损坏。服务接口测试全过所以没被发现，NAS 桌面图标直接渲染失败。
- 铁律：**绝对禁止对 `fpk/` 下所有文件无差别跑 `sed` 清 CR**，清理范围只能限定在 `${STAGE}/cmd/*`、`*.sh`、`manifest`、`wizard/*`、`config/*` 等纯文本文件。`.gitattributes` 已加 `*.png binary` / `*.PNG binary`。
- 1.0.0 防线：`scripts/verify-fpk.sh` 现在用 Python 解外层 `.fpk` tar 和内层 `app.tgz` tar，对里面每一个 `.png` 做逐块 CRC32 + zlib 解压完整性校验，并强制检查落盘 `ui/images/icon_64.png`(64×64)、`icon_256.png`(256×256)、`www/icon.png` 可完整解码，GitHub CI 每个包都会跑这套验收。
- 1.0.0 前端结构：方案 B「暖橙律动」+ 图标 A「暖橙声波」。改 `app.js` 卡片模板时三条红线不能破：① 任务卡根元素保留 `class="task..."` 与 `data-id`（事件委托靠 `closest('.task')` 找任务）；② 设备卡根元素保留 `class="rec"` 与 `data-id`；③ 弹窗 DOM id、`.mask.show`、`WHEEL_ITEM=36` 对应 CSS 高度（36px 行高/72px 垫片/180px 视窗）不要动。筛选状态只有前端变量 `activeFilter`，不落盘、不改后端。

> 版本号补充（2026-12-26 晚）：楠哥拍板正式版本号定为 **3.0**（包/manifest/Cargo 版本为 `3.0.0`，tag `v3.0.0`，页面徽标 `3.0`），内容即上述 1.0.0 定稿视觉与功能，后续维护一律从 `3.0.0` 起递增。

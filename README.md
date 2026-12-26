# Bark 定时推送 · Rust 版（飞牛 fnOS）

用 **Rust** 重写的飞牛 fnOS「Bark 定时推送」应用。功能、调度规则、`config.json` 数据结构和网页操作习惯 **1:1 对齐 Go 版 v2.5.11**，后端换成纯 Rust 单静态二进制（`tokio` + `axum` + `reqwest/rustls`），**不需要 Python、不需要 Go 运行环境、不内嵌任何运行时**。

- 原 Go 仓库（未改动）：[`cczhao12/fnos-barkpush`](https://github.com/cczhao12/fnos-barkpush)
- 本仓库：[`cczhao12/fnos-barkpush-rs`](https://github.com/cczhao12/fnos-barkpush-rs)
- 当前版本：**`3.0.0`**（版本号定为 3.0，对应此前预览定稿的新图标与新 UI）（只打 x86_64 / amd64，未签名 `--nosign`，个人自用）

### 3.0.0 更新亮点
- 全新「暖橙律动」UI + 新图标 A「暖橙声波」，新增下一次推送倒计时横幅与周期筛选胶囊；手机竖屏自动切换为单列大按钮布局。
- 修复 `0.1.0` 图标 PNG 被文本换行处理损坏、NAS 桌面不显示图标的问题；升级覆盖安装 3.0.0 正式包后桌面新图标即可正常显示（若桌面缓存未刷新，可刷新桌面或重启桌面客户端）。

---

## 先分清两个安装包（重要）

每次 CI 会同时打出两个 `.fpk`，用途完全不同，别装混：

| 包文件 | 应用名 `appname` | 桌面图标文字 | 监听端口 | 数据目录 | 适合场景 |
|---|---|---|---|---|---|
| `barkpush-rs_1.0.0_x86.fpk`（**并行隔离包，推荐先试这个**） | `barkpush-rs` | `Bark·Rust` | **18318**（固定） | `/vol1/@appdata/barkpush-rs` | **和现有 Go 版并排安装**。不抢 8317，也不共用配置——不会跟你现有的正式提醒重复推送。打开后是一套全新的空配置，自己建个测试任务体验即可 |
| `barkpush_1.0.0_x86.fpk`（**正式替换包**） | `barkpush` | `Bark 定时推送` | **8317**（固定） | `/vol1/@appdata/barkpush` | 确认 Rust 版好用后，用它直接覆盖升级现有 Go 版。`config.json` 字段完全兼容，老任务、设备列表、历史记录直接沿用 |

两个包的端口都是固定的，**安装向导里不用你填端口**（避免“装个应用还要自己选端口”的麻烦）；只有端口真被占用时才需要改安装目录下 `etc/settings.conf` 的 `PORT=`。

### 安装方法
1. 从 [Releases](https://github.com/cczhao12/fnos-barkpush-rs/releases)（或 Actions 最新构建的 artifact）下载对应的 `.fpk`。
2. 飞牛桌面 → 应用中心 → 左下角「手动安装」→ 选择下载的 `.fpk`（未签名包按系统提示继续即可）。
3. 如果装的是**正式替换包**且想直接接管老任务，覆盖安装时系统会保留 `/vol1/@appdata/barkpush` 数据目录；不放心可先在文件管理器里备份一下 `config.json`。
4. 安装后在桌面点开图标，右上角「添加设备」填入 Bark 的 Key（默认官方 `https://api.day.app`），点「测试」确认手机能收到，再建定时任务。

---

## 功能与对齐说明

保留 Go 版 v2.5.11 的全部功能：
- **多接收设备**：`recipients` 设备列表（名称 + 服务器地址 + Key），单台一键测试；被任务引用的设备禁止删除并提示还有几个任务在用。
- **六种建任务周期体验（五种底层调度）**：
  - **倒计时**（默认选项，N 小时 M 分钟后）：只在保存时折算成绝对时间的 `once` 单次任务，进程重启不会从头再数。
  - **单次**（`once`）：定时触发后自动停用并归入「已终止」（`finished=true`）。
  - **每天**（`daily`）、**每周**（`weekly`，`0=周一…6=周日`）、**每月**（`monthly`，支持 `doms` 多选 1–31 号；短月 31 号自动收敛到月末，2 月 30/31 号同时收敛到月末时**去重只推一次**）。
  - **按间隔**（`interval`）：从 `start` > `created` > 当前分钟起算，首次在起点后一个间隔触发（不会刚建成就立刻响）。
- **防打扰三道闸**：15 秒一轮 tick（启动后先等 3 秒）；创建时间晚于触发时刻不补推；`last_run >= prev` 不重复推；错过超过 **6 小时**只记「错过推送时间，已跳过」不补推。
- **推送可靠性**：
  - 先落盘 `last_run` + `推送中…` 再发请求，慢请求不会被下一轮重复触发（另加同任务并发去重保护）。
  - 客户端超时 **30 秒**（大于 bark-server 转发 APNs 的 20 秒上限，能拿到服务端真实报错）。
  - **定时任务**首次失败隔 **3 秒**自动重试一次；手动「立即推送」和「测试」只发一次不等太久。
  - 优先 `POST {server}/push` JSON（`volume` 为 1–10 的数字、0 时不带），失败回退旧版 `GET /{key}/{title}/{body}` URL 编码路径。
  - 模板变量 `{{date}}`、`{{time}}`、`{{datetime}}`、`{{weekday}}`、`{{host}}`。
- **配置安全与兼容**：`config.json` 权限 `0600`，写临时文件 `.tmp` 后原子 `rename`；数组永远序列化成 `[]` 而非 `null`；`history` 只留最近 **120** 条；老版只有全局 `bark_server` + `default_key` 的配置自动迁移成第一台「我的 iPhone」；旧 `once` 任务推过且关闭自动补判 `finished=true`。
- **前端原样保留**：无框架原生 HTML/CSS/JS（`fpk/app/www/`），无 npm 构建步骤。完整保留在飞牛 iOS App（WKWebView）里调好的所有细节：16px 输入框防自动放大、`visualViewport` 弹窗高度与键盘适配、时间滚轮、占位卡乐观更新、两步确认删除、窄屏竖排卡片、深浅色模式。前端文件随二进制**内嵌一份**（磁盘上存在 `www` 目录时优先读磁盘，和原版一样改完刷新即生效）。

---

## 技术栈与代码结构

- **后端**：Rust（工具链锁定 `rust-toolchain.toml` `1.100.1`），`tokio` + `axum 0.8` HTTP 服务，`reqwest 0.12`（`rustls-tls`，无 OpenSSL 动态依赖）请求 Bark，`chrono` 本地时区调度计算，`serde` / `serde_json` 配置读写，`include_dir` 内嵌前端兜底静态资源。编译产物为 **musl `static-pie` 纯静态链接** ELF。
- **生命周期**：沿用飞牛 bash 脚本约定（`cmd/main start|stop|status`，运行中 `status` exit 0、未运行 exit **3**，PID 文件管理 + `/proc/<pid>/cmdline` 防 PID 复用误判，停止超时 10 秒后 `SIGKILL` 兜底）。安装前不再检查 Python3。

```text
src/
├─ lib.rs       # 对外版本常量 VERSION
├─ main.rs      # 入口：TRIM_PKGVAR/TRIM_APPDEST/TRIM_SERVICE_PORT 解析、15s 调度循环、SIGTERM 优雅退出
├─ model.rs     # Task/Schedule/Recipient/History/Config 结构、normalize、倒计时折算、收件人优先级
├─ schedule.rs  # prevOccurrence / nextOccurrence（0=周一约定、短月去重、间隔与单次边界）
├─ store.rs     # config.json 加锁读写、0600 原子落盘、旧配置迁移、finished 兼容推断
├─ push.rs      # Bark POST /push 与 GET 回退、URL 转义、30s 超时、3s 重试一次、模板渲染
├─ app.rs       # tick 三道闸、run_task 推送中占位/历史 120 条/单次收摊、并发防重入、日志
├─ web.rs       # 全部 /api 路由（含局部更新 enabled、409 占用保护）、静态文件防穿越与内嵌兜底
└─ tests.rs     # 单测与基于内存/本地回环 HTTP 的集成测试
```

---

## 本地编译、测试与打包（Linux / CI）

仓库 `.cargo/config.toml` 配了国内 `rsproxy` 镜像加速拉 crates（GitHub CI 里会临时移走直连 crates.io）。`Cargo.lock` 已提交，构建统一带 `--locked`。

```bash
# 1. 单元测试与接口集成测试（含假 Bark HTTP 服务测试超时/重试/报错透传，不消耗真实推送额度）
cargo test --locked --lib

# 2. 前端 JS 语法检查（有 Node 时）
node --check fpk/app/www/app.js

# 3. 编译纯静态 musl 二进制（Linux 需先装 musl-tools）
export CC_x86_64_unknown_linux_musl=musl-gcc
unset CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER   # 不要用 musl-gcc 覆盖 LINKER，否则会链出非静态 PIE
cargo build --locked --release --target x86_64-unknown-linux-musl
file target/x86_64-unknown-linux-musl/release/barkpush # 应显示 static-pie linked

# 4. 打包（会自动准备飞牛官方 fnpack 1.3.3；未签名 --nosign）
# 并行隔离包 barkpush-rs（默认端口 18318）：
APP_NAME=barkpush-rs bash scripts/package-fpk.sh "$(pwd)/target/x86_64-unknown-linux-musl/release/barkpush" 1.0.0
# 正式替换包 barkpush（端口 8317）：
APP_NAME=barkpush SERVICE_PORT=8317 bash scripts/package-fpk.sh "$(pwd)/target/x86_64-unknown-linux-musl/release/barkpush" 1.0.0

# 5. 解包黑盒验收（真实走 cmd/main 启动、curl 接口、停止后 status 返回 3）
bash scripts/verify-fpk.sh dist/barkpush-rs_1.0.0_x86.fpk 18318 barkpush-rs
bash scripts/verify-fpk.sh dist/barkpush_1.0.0_x86.fpk 8317 barkpush
```

开发模式直跑（默认 `18317` 端口，数据落 `.devdata/`）：`bash scripts/dev.sh`。

### GitHub Actions 与发版
- push 到 `main` 或手动触发：跑测试 → 编译静态 musl → 打两个 `.fpk` → 各跑一遍解包黑盒验收 → 上传 artifact（保留 30 天）。
- 打 tag `v*` 推送：除了上述流程，自动创建 GitHub Release 并上传两个 `.fpk` 与 `SHA256SUMS.txt`。
- 注意：版本号只在一处主源头维护——`src/lib.rs` 的 `VERSION`、`Cargo.toml` 的 `version`、`fpk/manifest` 的 `version` 以及 `package-fpk.sh` 传入的版本参数保持一致（CI 固定传 `1.0.0`，升级发版时一并改）。

---

## License

MIT License（沿用原项目 `LICENSE`）。前端界面与交互设计源自原作者（楠哥）的 `fnos-barkpush` 项目。

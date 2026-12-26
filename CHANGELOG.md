# Changelog

## 1.0.0（2026-12-26，视觉与图标正式版）

- 全新「暖橙律动」UI：暖橙渐变下一次提醒横幅（带实时倒计时）、周期筛选胶囊（全部 / 单次 / 每天 / 每周 / 按间隔 / 已暂停）、彩色周期图标任务卡、右侧接收设备与最近推送面板；保留原生无构建 HTML/CSS/JS 与飞牛 iOS WKWebView 全部适配（16px 防缩放、--appvh 底部抽屉、滚轮 36px 行距、触摸优化）。
- 新图标 A「暖橙声波」：珊瑚橙到莓红渐变超椭圆底 + 白铃铛与推送声波弧，同步替换包内 `ICON.PNG`、`ICON_256.PNG`、`app/ui/images/icon_64.png`、`icon_256.png`、`app/www/icon.png` 五处图标。
- 修复 `0.1.0` 图标不显示问题：旧版图标 PNG 曾被文本换行清理误删压缩流内 `0D` 字节而损坏；现已改用纯二进制无损导出，并在 `.gitattributes` 声明 `*.png binary`，`verify-fpk.sh` 与 GitHub CI 自动校验所有包内 PNG 的 CRC 与 zlib 解压完整性及桌面图标尺寸。

## 0.1.0（2026-12-26，Rust 重写首版）

- 后端从 Go 1.23（v2.5.11）完整重写为 Rust（tokio + axum + reqwest/rustls），编译为 x86_64 musl `static-pie` 纯静态单二进制，不再依赖系统 Python3。
- 配置 `config.json` 字段与语义 1:1 兼容 Go v2.5.11（含 `recipients` 多设备、`doms` 每月多选短月去重、倒计时保存折算 `once`、6 小时补推宽限、失败 3 秒重试一次、120 条历史上限、0600 原子写入与老版全局 Key 自动迁移）。
- 前端原样保留 Go 版经过飞牛 iOS App 打磨的原生 HTML/CSS/JS，并内嵌进二进制兜底，无构建依赖。
- 安装向导去掉手动填端口项，端口固定。提供两种安装包：并行隔离包 `barkpush-rs`（端口 18318，可与 Go 版共存）和正式替换包 `barkpush`（端口 8317，覆盖升级沿用旧配置）。

# Changelog

## 0.1.0（2026-12-26，Rust 重写首版）

- 后端从 Go 1.23（v2.5.11）完整重写为 Rust（tokio + axum + reqwest/rustls），编译为 x86_64 musl `static-pie` 纯静态单二进制，不再依赖系统 Python3。
- 配置 `config.json` 字段与语义 1:1 兼容 Go v2.5.11（含 `recipients` 多设备、`doms` 每月多选短月去重、倒计时保存折算 `once`、6 小时补推宽限、失败 3 秒重试一次、120 条历史上限、0600 原子写入与老版全局 Key 自动迁移）。
- 前端原样保留 Go 版经过飞牛 iOS App 打磨的原生 HTML/CSS/JS，并内嵌进二进制兜底，无构建依赖。
- 安装向导去掉手动填端口项，端口固定。提供两种安装包：并行隔离包 `barkpush-rs`（端口 18318，可与 Go 版共存）和正式替换包 `barkpush`（端口 8317，覆盖升级沿用旧配置）。

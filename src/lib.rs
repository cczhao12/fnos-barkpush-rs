//! BarkPush（飞牛 fnOS Bark 定时推送）Rust 后端库。
//! 功能与数据语义对齐 Go 版 v2.5.11，配置 `config.json` 字段保持兼容。

pub mod app;
pub mod model;
pub mod push;
pub mod schedule;
pub mod store;
pub mod web;

pub const VERSION: &str = "1.0.0";

#[cfg(test)]
mod tests;

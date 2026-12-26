use barkpush::app::App;
use barkpush::store::Store;
use barkpush::{VERSION};
use chrono::Local;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

fn env_or(key: &str, def: &str) -> String {
    match std::env::var(key) {
        Ok(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => def.to_string(),
    }
}

/// 端口优先级：TRIM_SERVICE_PORT 环境变量 > settings.conf 的 PORT= > 8317（与 Go 代码执行顺序一致）。
fn resolve_port(etc_dir: &Path) -> u16 {
    fn valid(p: Option<u32>) -> Option<u16> {
        p.filter(|p| (1024..=65535).contains(p)).map(|p| p as u16)
    }
    if let Ok(v) = std::env::var("TRIM_SERVICE_PORT") {
        if let Some(p) = valid(v.trim().parse::<u32>().ok()) {
            return p;
        }
    }
    if let Ok(txt) = std::fs::read_to_string(etc_dir.join("settings.conf")) {
        for line in txt.lines() {
            let line = line.trim();
            if !line.starts_with("PORT") {
                continue;
            }
            if let Some((_, rhs)) = line.split_once('=') {
                if let Some(p) = valid(rhs.trim().parse::<u32>().ok()) {
                    return p;
                }
            }
        }
    }
    8317
}

fn resolve_www(app_dir: &Path, exe_dir: &Path) -> PathBuf {
    if let Ok(w) = std::env::var("BARKPUSH_WWW") {
        let p = PathBuf::from(w.trim());
        if !w.trim().is_empty() && p.is_dir() {
            return p;
        }
    }
    for c in [app_dir.join("www"), exe_dir.join("www"), PathBuf::from("/var/apps/barkpush/target/www")] {
        if c.is_dir() {
            return c;
        }
    }
    // 目录不存在时 web 层会自动回退到二进制内嵌的 www 资源
    app_dir.join("www")
}

#[tokio::main]
async fn main() {
    let app_dir = PathBuf::from(env_or("TRIM_APPDEST", "/var/apps/barkpush/target"));
    let var_dir = PathBuf::from(env_or("TRIM_PKGVAR", "/var/apps/barkpush/var"));
    let etc_dir = PathBuf::from(env_or("TRIM_PKGETC", "/var/apps/barkpush/etc"));
    let version = env_or("TRIM_APPVER", VERSION);

    if let Err(e) = std::fs::create_dir_all(&var_dir) {
        eprintln!("无法创建数据目录 {}: {e}", var_dir.display());
    }

    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default();
    let www_dir = resolve_www(&app_dir, &exe_dir);
    let log_path = var_dir.join("app.log");

    let (store, note) = Store::open(var_dir.join("config.json"));
    let app = App::new(store, version, log_path);
    if let Some(n) = note {
        app.log(&n);
    }

    let port = resolve_port(&etc_dir);
    let listener = match tokio::net::TcpListener::bind(("0.0.0.0", port)).await {
        Ok(l) => l,
        Err(e) => {
            app.log(&format!("服务启动失败：{e}"));
            eprintln!("服务启动失败（端口 {port} 可能被占用）：{e}");
            std::process::exit(1);
        }
    };

    let (tx, rx) = watch::channel(false);
    let sched_app = Arc::clone(&app);
    let mut sched_rx = rx.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(3)) => {}
            _ = sched_rx.changed() => return,
        }
        let mut ticker = tokio::time::interval(Duration::from_secs(15));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = ticker.tick() => sched_app.tick(Local::now()).await,
                _ = sched_rx.changed() => {
                    if *sched_rx.borrow() { return; }
                }
            }
        }
    });

    let app_sig = Arc::clone(&app);
    let shutdown_signal = async move {
        #[cfg(unix)]
        {
            let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("sigterm");
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
        app_sig.log("收到退出信号，正在关闭…");
    };
    app.log(&format!("barkpush 已启动，监听 0.0.0.0:{port}，界面目录 {}，数据目录 {}", www_dir.display(), var_dir.display()));
    let router = barkpush::web::build_router(Arc::clone(&app), www_dir);
    let graceful = async move {
        shutdown_signal.await;
        let _ = tx.send(true);
    };
    if let Err(e) = axum::serve(listener, router).with_graceful_shutdown(graceful).await {
        app.log(&format!("HTTP 服务异常退出：{e}"));
        std::process::exit(1);
    }
}

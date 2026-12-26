use crate::app::App;
use crate::model::{
    find_recipient, add_history, now_ts, Recipient, Task, Schedule, History, DEFAULT_SERVER,
};
use crate::push::{bark_push, normalize_server, PushMsg};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{header, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::Router;
use chrono::Local;
use include_dir::{include_dir, Dir};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

static EMBEDDED_WWW: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/fpk/app/www");

#[derive(Clone)]
struct WebState {
    app: Arc<App>,
    www_dir: PathBuf,
}

pub fn build_router(app: Arc<App>, www_dir: PathBuf) -> Router {
    let st = WebState { app, www_dir };
    Router::new()
        .route("/api/state", get(api_state))
        .route("/api/ping", any(api_ping))
        .route("/api/settings", post(api_settings))
        .route("/api/tasks", post(api_task_create))
        .route("/api/tasks/{id}", post(api_task_update).delete(api_task_delete))
        .route("/api/run/{id}", post(api_run))
        .route("/api/delete/{id}", post(api_delete_alias))
        .route("/api/recipients", post(api_recipient_create))
        .route("/api/recipients/{id}", post(api_recipient_update).delete(api_recipient_delete))
        .route("/api/recipients/{id}/test", post(api_recipient_test))
        .route("/api/test", post(api_test))
        .route("/api/history/clear", post(api_history_clear))
        .fallback(fallback)
        .layer(DefaultBodyLimit::max(1 << 20))
        .with_state(st)
}

fn json_resp(status: StatusCode, v: &impl Serialize) -> Response {
    let body = match serde_json::to_string(v) {
        Ok(mut s) => {
            s.push('\n');
            s
        }
        Err(_) => "{\"ok\":false,\"error\":\"序列化失败\"}\n".to_string(),
    };
    (
        status,
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

fn ok_state(app: &App) -> Response {
    json_resp(StatusCode::OK, &json!({ "ok": true, "state": app.snapshot() }))
}

fn fail(status: StatusCode, msg: &str) -> Response {
    json_resp(status, &json!({ "ok": false, "error": msg }))
}

fn decode_map(b: &[u8]) -> Option<Map<String, Value>> {
    if String::from_utf8_lossy(b).trim().is_empty() {
        return Some(Map::new());
    }
    serde_json::from_slice::<Map<String, Value>>(b).ok()
}

/// 前端提交的字段覆盖到已有任务上；id/created/last_run 等由服务端维护的字段忽略。
fn apply_map(t: &mut Task, m: &Map<String, Value>) {
    for (k, v) in m {
        match k.as_str() {
            "id" | "created" | "last_run" | "last_result" | "last_result_ok" | "finished" | "next_run" | "recipient_name" => {}
            "recipient_id" => if let Some(s) = v.as_str() { t.recipient_id = s.trim().to_string(); },
            "name" => if let Some(s) = v.as_str() { t.name = s.to_string(); },
            "enabled" => if let Some(b) = v.as_bool() {
                t.enabled = b;
                if b { t.finished = false; }
            },
            "server" => if let Some(s) = v.as_str() { t.server = s.to_string(); },
            "key" => if let Some(s) = v.as_str() { t.key = s.to_string(); },
            "title" => if let Some(s) = v.as_str() { t.title = s.to_string(); },
            "body" => if let Some(s) = v.as_str() { t.body = s.to_string(); },
            "level" => if let Some(s) = v.as_str() { t.level = s.to_string(); },
            "group" => if let Some(s) = v.as_str() { t.group = s.to_string(); },
            "sound" => if let Some(s) = v.as_str() { t.sound = s.to_string(); },
            "volume" => {
                if let Some(f) = v.as_f64() {
                    t.volume = f as i64 as i32;
                } else if let Some(s) = v.as_str() {
                    if let Ok(n) = s.trim().parse::<i32>() {
                        t.volume = n;
                    }
                }
            }
            "icon" => if let Some(s) = v.as_str() { t.icon = s.to_string(); },
            "schedule" => {
                if let Ok(sc) = serde_json::from_value::<Schedule>(v.clone()) {
                    t.schedule = sc;
                }
            }
            _ => {}
        }
    }
}

fn apply_recipient(r: &mut Recipient, m: &Map<String, Value>) {
    if let Some(s) = m.get("name").and_then(|v| v.as_str()) { r.name = s.to_string(); }
    if let Some(s) = m.get("server").and_then(|v| v.as_str()) { r.server = s.to_string(); }
    if let Some(s) = m.get("key").and_then(|v| v.as_str()) { r.key = s.to_string(); }
}

fn new_id(tasks: &[Task]) -> String {
    let base = Local::now().timestamp_millis();
    for i in 0..1000i64 {
        let id = format!("t{}", base + i);
        if !tasks.iter().any(|t| t.id == id) {
            return id;
        }
    }
    format!("t{}", Local::now().timestamp_nanos_opt().unwrap_or(base))
}

fn new_recipient_id(recs: &[Recipient]) -> String {
    let base = Local::now().timestamp_millis();
    for i in 0..1000i64 {
        let id = format!("r{}", base + i);
        if !recs.iter().any(|r| r.id == id) {
            return id;
        }
    }
    format!("r{}", Local::now().timestamp_nanos_opt().unwrap_or(base))
}

async fn api_state(State(st): State<WebState>) -> Response {
    json_resp(StatusCode::OK, &st.app.snapshot())
}

async fn api_ping(State(st): State<WebState>) -> Response {
    json_resp(StatusCode::OK, &json!({ "ok": true, "version": st.app.version }))
}

async fn api_settings(State(st): State<WebState>, body: Bytes) -> Response {
    let Some(m) = decode_map(&body) else { return fail(StatusCode::BAD_REQUEST, "请求格式不正确"); };
    let server = m.get("bark_server").and_then(|v| v.as_str()).map(normalize_server).unwrap_or_else(|| DEFAULT_SERVER.to_string());
    let key = m.get("default_key").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if let Err(e) = st.app.store.mutate(move |c| { c.bark_server = server; c.default_key = key; }) {
        return fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("保存失败：{e}"));
    }
    st.app.log(&format!("全局设置已更新：{}", st.app.store.view().bark_server));
    ok_state(&st.app)
}

async fn api_task_create(State(st): State<WebState>, body: Bytes) -> Response {
    let Some(m) = decode_map(&body) else { return fail(StatusCode::BAD_REQUEST, "请求格式不正确"); };
    let res = st.app.store.mutate(|c| {
        let mut t = Task { enabled: true, level: "active".to_string(), ..Default::default() };
        apply_map(&mut t, &m);
        t.resolve_countdown(Local::now());
        t.normalize();
        t.id = new_id(&c.tasks);
        t.created = now_ts();
        c.tasks.push(t);
    });
    if let Err(e) = res {
        return fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("保存失败：{e}"));
    }
    let last = st.app.store.view().tasks.last().map(|t| (t.name.clone(), t.schedule.kind.clone()));
    if let Some((name, kind)) = last {
        st.app.log(&format!("新建任务：{name}（{kind}）"));
    }
    ok_state(&st.app)
}

async fn api_task_update(State(st): State<WebState>, Path(id): Path<String>, body: Bytes) -> Response {
    if id.trim().is_empty() { return fail(StatusCode::BAD_REQUEST, "缺少任务 ID"); }
    let Some(m) = decode_map(&body) else { return fail(StatusCode::BAD_REQUEST, "请求格式不正确"); };
    let mut exists = false;
    let res = st.app.store.mutate(|c| {
        if let Some(t) = c.tasks.iter_mut().find(|t| t.id == id) {
            exists = true;
            apply_map(t, &m);
            t.resolve_countdown(Local::now());
            t.normalize();
        }
    });
    if let Err(e) = res { return fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("保存失败：{e}")); }
    if !exists { return fail(StatusCode::NOT_FOUND, "任务不存在"); }
    ok_state(&st.app)
}

async fn do_delete_task(st: &WebState, id: &str) -> Response {
    if id.trim().is_empty() { return fail(StatusCode::BAD_REQUEST, "缺少任务 ID"); }
    let mut exists = false;
    let mut name = String::new();
    let res = st.app.store.mutate(|c| {
        if let Some(pos) = c.tasks.iter().position(|t| t.id == id) {
            exists = true;
            name = c.tasks[pos].name.clone();
            c.tasks.remove(pos);
        }
    });
    if let Err(e) = res { return fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("删除失败：{e}")); }
    if !exists { return fail(StatusCode::NOT_FOUND, "任务不存在"); }
    st.app.log(&format!("删除任务：{name}"));
    ok_state(&st.app)
}

async fn api_task_delete(State(st): State<WebState>, Path(id): Path<String>) -> Response {
    do_delete_task(&st, &id).await
}

async fn api_delete_alias(State(st): State<WebState>, Path(id): Path<String>) -> Response {
    do_delete_task(&st, &id).await
}

async fn api_run(State(st): State<WebState>, Path(id): Path<String>) -> Response {
    match st.app.run_by_id(&id, "手动").await {
        Some((ok, msg)) => json_resp(StatusCode::OK, &json!({ "ok": ok, "message": msg, "state": st.app.snapshot() })),
        None => fail(StatusCode::NOT_FOUND, "任务不存在"),
    }
}

async fn api_recipient_create(State(st): State<WebState>, body: Bytes) -> Response {
    let Some(m) = decode_map(&body) else { return fail(StatusCode::BAD_REQUEST, "请求格式不正确"); };
    let res = st.app.store.mutate(|c| {
        let mut r = Recipient { created: now_ts(), ..Default::default() };
        apply_recipient(&mut r, &m);
        r.id = new_recipient_id(&c.recipients);
        r.normalize();
        c.recipients.push(r);
    });
    if let Err(e) = res { return fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("保存失败：{e}")); }
    ok_state(&st.app)
}

async fn api_recipient_update(State(st): State<WebState>, Path(id): Path<String>, body: Bytes) -> Response {
    if id.trim().is_empty() { return fail(StatusCode::BAD_REQUEST, "缺少设备 ID"); }
    let Some(m) = decode_map(&body) else { return fail(StatusCode::BAD_REQUEST, "请求格式不正确"); };
    let mut exists = false;
    let res = st.app.store.mutate(|c| {
        if let Some(r) = c.recipients.iter_mut().find(|r| r.id == id) {
            exists = true;
            apply_recipient(r, &m);
            r.normalize();
        }
    });
    if let Err(e) = res { return fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("保存失败：{e}")); }
    if !exists { return fail(StatusCode::NOT_FOUND, "设备不存在"); }
    ok_state(&st.app)
}

async fn api_recipient_delete(State(st): State<WebState>, Path(id): Path<String>) -> Response {
    let cfg = st.app.store.view();
    let used = cfg.tasks.iter().filter(|t| t.recipient_id == id).count();
    if used > 0 && find_recipient(&cfg, &id).is_some() {
        return fail(StatusCode::CONFLICT, &format!("还有 {used} 个任务在给这台设备发消息，先改掉它们再删"));
    }
    let mut exists = false;
    let mut name = String::new();
    let res = st.app.store.mutate(|c| {
        if let Some(pos) = c.recipients.iter().position(|r| r.id == id) {
            exists = true;
            name = c.recipients[pos].name.clone();
            c.recipients.remove(pos);
        }
    });
    if let Err(e) = res { return fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("删除失败：{e}")); }
    if !exists { return fail(StatusCode::NOT_FOUND, "设备不存在"); }
    st.app.log(&format!("删除接收设备：{name}"));
    ok_state(&st.app)
}

async fn api_recipient_test(State(st): State<WebState>, Path(id): Path<String>) -> Response {
    let cfg = st.app.store.view();
    let Some(rec) = find_recipient(&cfg, &id).cloned() else { return fail(StatusCode::NOT_FOUND, "设备不存在"); };
    let msg_req = PushMsg {
        server: rec.server.clone(),
        key: rec.key.clone(),
        title: "Bark 定时推送 · 测试".to_string(),
        body: "这条消息来自飞牛 NAS，说明这台设备的地址和 Key 都能用。".to_string(),
        level: "active".to_string(),
        ..Default::default()
    };
    let (ok, msg) = bark_push(&st.app.http, &msg_req).await;
    let hmsg = msg.clone();
    let rname = rec.name.clone();
    let _ = st.app.store.mutate(move |c| {
        add_history(c, History {
            time: now_ts(), task: "测试推送".to_string(),
            title: "Bark 定时推送 · 测试".to_string(),
            body: "这条消息来自飞牛 NAS，说明这台设备的地址和 Key 都能用。".to_string(),
            level: "active".to_string(), recipient: rname, ok, message: hmsg, reason: "测试".to_string(),
        });
    });
    st.app.log(&format!("测试推送 -> {}：{}", rec.name, if ok { "成功" } else { "失败" }));
    json_resp(StatusCode::OK, &json!({ "ok": ok, "message": msg, "state": st.app.snapshot() }))
}

async fn api_test(State(st): State<WebState>, body: Bytes) -> Response {
    let Some(m) = decode_map(&body) else { return fail(StatusCode::BAD_REQUEST, "请求格式不正确"); };
    let cfg = st.app.store.view();
    let mut server = m.get("server").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let mut key = m.get("key").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if server.trim().is_empty() { server = cfg.bark_server.clone(); }
    if key.trim().is_empty() { key = cfg.default_key.clone(); }
    let mut title = m.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let mut body_s = m.get("body").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let level = m.get("level").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if title.is_empty() { title = "Bark 定时推送 · 测试".to_string(); }
    if body_s.is_empty() { body_s = "如果你看到这条消息，说明 NAS 已经能推送到手机了。".to_string(); }

    let msg_req = PushMsg {
        server, key, title: title.clone(), body: body_s.clone(),
        level: level.clone(), ..Default::default()
    };
    let (ok, msg) = bark_push(&st.app.http, &msg_req).await;
    let hmsg = msg.clone();
    let htitle = title.clone();
    let hbody = body_s.clone();
    let hlevel = level.clone();
    let _ = st.app.store.mutate(move |c| {
        add_history(c, History {
            time: now_ts(), task: "测试推送".to_string(), title: htitle, body: hbody,
            level: hlevel, recipient: String::new(), ok, message: hmsg, reason: "测试".to_string(),
        });
    });
    st.app.log(&format!("测试推送 -> {}", if ok { "成功" } else { "失败" }));
    json_resp(StatusCode::OK, &json!({ "ok": ok, "message": msg, "state": st.app.snapshot() }))
}

async fn api_history_clear(State(st): State<WebState>) -> Response {
    if let Err(e) = st.app.store.mutate(|c| c.history.clear()) {
        return fail(StatusCode::INTERNAL_SERVER_ERROR, &format!("清空失败：{e}"));
    }
    ok_state(&st.app)
}

async fn fallback(State(st): State<WebState>, method: Method, uri: Uri) -> Response {
    let path = uri.path();
    if path.starts_with("/api/") {
        return fail(StatusCode::NOT_FOUND, "接口不存在");
    }
    if method != Method::GET && method != Method::HEAD {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            [(header::ALLOW, "GET, HEAD"), (header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "method not allowed\n",
        )
            .into_response();
    }
    let is_head = method == Method::HEAD;
    serve_static(&st.www_dir, path, is_head)
}

fn mime_for(rel: &str) -> &'static str {
    let ext = rel.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "application/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

fn clean_rel(raw: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for seg in raw.trim_start_matches('/').split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    if parts.is_empty() {
        parts.push("index.html");
    }
    Some(parts.join("/"))
}

fn serve_static(www_dir: &FsPath, req_path: &str, is_head: bool) -> Response {
    let Some(rel) = clean_rel(req_path) else { return not_found_page(); };
    let full = www_dir.join(&rel);
    if full.is_file() {
        if let Ok(bytes) = std::fs::read(&full) {
            let body = if is_head { Vec::new() } else { bytes };
            return (
                StatusCode::OK,
                [(header::CONTENT_TYPE, mime_for(&rel)), (header::CACHE_CONTROL, "no-cache")],
                body,
            )
                .into_response();
        }
    }
    if let Some(f) = EMBEDDED_WWW.get_file(FsPath::new(&rel)) {
        let body = if is_head { Vec::new() } else { f.contents().to_vec() };
        return (
            StatusCode::OK,
            [(header::CONTENT_TYPE, mime_for(&rel)), (header::CACHE_CONTROL, "no-cache")],
            body,
        )
            .into_response();
    }
    not_found_page()
}

fn not_found_page() -> Response {
    (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        "404 page not found\n",
    )
        .into_response()
}

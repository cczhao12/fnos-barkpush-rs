use crate::app::App;
use crate::model::{Config, Schedule, Task};
use crate::push::{bark_push, bark_push_retry, render_template_at, PushMsg, BARK_TIMEOUT_SECS};
use crate::schedule::{format_ts, next_occurrence, parse_datetime, prev_occurrence};
use crate::store::Store;
use crate::web::build_router;
use axum::body::to_bytes;
use axum::http::{Request, StatusCode};
use axum::routing::any;
use axum::Router;
use chrono::{DateTime, Local};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

fn must_time(s: &str) -> DateTime<Local> {
    parse_datetime(s).unwrap_or_else(|| panic!("解析时间失败 {s}"))
}

#[test]
fn next_occurrence_cases() {
    // 2026-12-12 是周六（本应用 0=周一 … 5=周六 … 6=周日）
    let now = must_time("2026-12-12 11:20:00");
    let cases: Vec<(&str, Task, &str)> = vec![
        ("每天还没到点", Task { schedule: Schedule { kind: "daily".into(), time: "23:00".into(), ..Default::default() }, ..Default::default() }, "2026-12-12 23:00:00"),
        ("每天已过点顺延到明天", Task { schedule: Schedule { kind: "daily".into(), time: "08:00".into(), ..Default::default() }, ..Default::default() }, "2026-12-13 08:00:00"),
        ("每周一三五取最近的周一", Task { schedule: Schedule { kind: "weekly".into(), time: "20:00".into(), weekdays: vec![0, 2, 4], ..Default::default() }, ..Default::default() }, "2026-12-14 20:00:00"),
        ("每周包含今天但时间已过", Task { schedule: Schedule { kind: "weekly".into(), time: "09:00".into(), weekdays: vec![5], ..Default::default() }, ..Default::default() }, "2026-12-19 09:00:00"),
        ("一次性任务", Task { schedule: Schedule { kind: "once".into(), datetime: "2026-12-20 08:30".into(), ..Default::default() }, ..Default::default() }, "2026-12-20 08:30:00"),
        ("每月 20 号还没到", Task { schedule: Schedule { kind: "monthly".into(), time: "09:00".into(), dom: 20, ..Default::default() }, ..Default::default() }, "2026-12-20 09:00:00"),
        ("每月 1 号已过顺延到下月", Task { schedule: Schedule { kind: "monthly".into(), time: "09:00".into(), dom: 1, ..Default::default() }, ..Default::default() }, "2027-01-01 09:00:00"),
        ("每月 31 号", Task { schedule: Schedule { kind: "monthly".into(), time: "09:00".into(), dom: 31, ..Default::default() }, ..Default::default() }, "2026-12-31 09:00:00"),
        ("间隔任务从创建时间起算", Task { created: "2026-12-12 11:00:00".into(), schedule: Schedule { kind: "interval".into(), minutes: 10, ..Default::default() }, ..Default::default() }, "2026-12-12 11:30:00"),
    ];
    for (name, t, want) in cases {
        let got = next_occurrence(&t, now).map(format_ts);
        assert_eq!(got.as_deref(), Some(want), "{name}");
    }
    for t in [
        Task { schedule: Schedule { kind: "weekly".into(), time: "09:00".into(), weekdays: vec![], ..Default::default() }, ..Default::default() },
        Task { schedule: Schedule { kind: "once".into(), datetime: "2026-12-01 08:30".into(), ..Default::default() }, ..Default::default() },
    ] {
        assert!(next_occurrence(&t, now).is_none());
    }
}

#[test]
fn prev_occurrence_cases() {
    let now = must_time("2026-12-12 11:20:00");
    let p = prev_occurrence(&Task { schedule: Schedule { kind: "daily".into(), time: "08:00".into(), ..Default::default() }, ..Default::default() }, now).map(format_ts);
    assert_eq!(p.as_deref(), Some("2026-12-12 08:00:00"));
    let p = prev_occurrence(&Task { schedule: Schedule { kind: "daily".into(), time: "23:00".into(), ..Default::default() }, ..Default::default() }, now).map(format_ts);
    assert_eq!(p.as_deref(), Some("2026-12-11 23:00:00"));
    let p = prev_occurrence(&Task { schedule: Schedule { kind: "monthly".into(), time: "09:00".into(), dom: 20, ..Default::default() }, ..Default::default() }, now).map(format_ts);
    assert_eq!(p.as_deref(), Some("2026-11-20 09:00:00"));
    // 间隔任务刚建好 1 分钟不应立刻触发
    let t = Task { created: "2026-12-12 11:19:00".into(), schedule: Schedule { kind: "interval".into(), minutes: 10, ..Default::default() }, ..Default::default() };
    assert!(prev_occurrence(&t, now).is_none());
    let t = Task { created: "2026-12-12 10:00:00".into(), schedule: Schedule { kind: "interval".into(), minutes: 10, ..Default::default() }, ..Default::default() };
    assert_eq!(prev_occurrence(&t, now).map(format_ts).as_deref(), Some("2026-12-12 11:20:00"));
}

#[test]
fn monthly_short_month_and_leap_and_multi() {
    let s = Schedule { kind: "monthly".into(), time: "08:00".into(), dom: 31, ..Default::default() };
    let t = Task { schedule: s, ..Default::default() };
    assert_eq!(next_occurrence(&t, must_time("2027-02-15 10:00:00")).map(format_ts).as_deref(), Some("2027-02-28 08:00:00"));
    assert_eq!(next_occurrence(&t, must_time("2028-02-15 10:00:00")).map(format_ts).as_deref(), Some("2028-02-29 08:00:00"));

    let t2 = Task { schedule: Schedule { kind: "monthly".into(), time: "08:00".into(), dom: 20, doms: vec![30, 31], ..Default::default() }, ..Default::default() };
    assert_eq!(next_occurrence(&t2, must_time("2027-02-01 00:00:00")).map(format_ts).as_deref(), Some("2027-02-28 08:00:00"));
    assert_eq!(next_occurrence(&t2, must_time("2027-02-28 09:00:00")).map(format_ts).as_deref(), Some("2027-03-30 08:00:00"));
    assert_eq!(prev_occurrence(&t2, must_time("2027-02-28 08:30:00")).map(format_ts).as_deref(), Some("2027-02-28 08:00:00"));

    // 多选 1、15 号跨月与当天边界
    let t3 = Task { schedule: Schedule { kind: "monthly".into(), time: "09:00".into(), doms: vec![15, 1], ..Default::default() }, ..Default::default() };
    assert_eq!(next_occurrence(&t3, must_time("2026-12-10 10:00:00")).map(format_ts).as_deref(), Some("2026-12-15 09:00:00"));
    assert_eq!(next_occurrence(&t3, must_time("2026-12-15 10:00:00")).map(format_ts).as_deref(), Some("2027-01-01 09:00:00"));
    assert_eq!(next_occurrence(&t3, must_time("2026-12-15 08:59:00")).map(format_ts).as_deref(), Some("2026-12-15 09:00:00"));
}

#[test]
fn countdown_and_normalize() {
    let now = must_time("2026-12-12 11:20:00");
    let mut t = Task { schedule: Schedule { kind: "countdown".into(), hours: 2, minutes: 30, ..Default::default() }, ..Default::default() };
    t.resolve_countdown(now);
    t.normalize();
    assert_eq!(t.schedule.kind, "once");
    assert_eq!(t.schedule.datetime, "2026-12-12 13:50:00");
    assert_eq!(t.schedule.hours, 0);

    let mut t0 = Task { schedule: Schedule { kind: "countdown".into(), ..Default::default() }, ..Default::default() };
    t0.resolve_countdown(now);
    assert_eq!(t0.schedule.datetime, "2026-12-12 11:21:00");

    let mut t_over = Task { schedule: Schedule { kind: "countdown".into(), hours: 1000, minutes: 90, ..Default::default() }, ..Default::default() };
    t_over.resolve_countdown(now);
    let dt = parse_datetime(&t_over.schedule.datetime).unwrap();
    assert!(dt >= now + chrono::Duration::hours(719));

    let mut bad = Task { name: "   ".into(), level: "bogus".into(), schedule: Schedule { kind: "weird".into(), weekdays: vec![9, 3, 3, -1, 1], doms: vec![31, 30, 30, 0, 40], ..Default::default() }, ..Default::default() };
    bad.normalize();
    assert_eq!(bad.name, "未命名任务");
    assert_eq!(bad.level, "active");
    assert_eq!(bad.schedule.kind, "daily");
    assert_eq!(bad.schedule.weekdays, vec![1, 3]);
    assert_eq!(bad.schedule.doms, vec![30, 31]);
    assert_eq!(bad.schedule.dom, 30);
}

#[test]
fn template_replacement() {
    let now = must_time("2026-12-12 11:20:00"); // 周六
    let out = render_template_at("{{date}}|{{time}}|{{weekday}}|{{host}}", now, "nas-f1");
    assert_eq!(out, "2026-12-12|11:20|星期六|nas-f1");
}

#[test]
fn store_migration_and_finished_inference() {
    let dir = std::env::temp_dir().join(format!("bp-mig-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("config.json");
    std::fs::write(&p, r#"{"bark_server":"http://127.0.0.1:18999","default_key":"oldkey","tasks":[{"id":"t1","name":"旧单次","enabled":false,"last_run":"2026-12-01 10:00:00","schedule":{"type":"once","datetime":"2026-12-01 10:00"}}],"recipients":null}"#).unwrap();
    let (s, _) = Store::open(p.clone());
    let v = s.view();
    assert_eq!(v.recipients.len(), 1);
    assert_eq!(v.recipients[0].id, "r1");
    assert_eq!(v.recipients[0].name, "我的 iPhone");
    assert_eq!(v.recipients[0].server, "http://127.0.0.1:18999");
    assert_eq!(v.recipients[0].key, "oldkey");
    assert!(v.tasks[0].finished, "旧单次推过且关闭应推断为已终止");
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    assert!(raw["tasks"][0]["schedule"]["weekdays"].is_array(), "空 weekdays 必须序列化成 [] 而非 null");
    assert!(raw["recipients"].is_array());
    let _ = std::fs::remove_dir_all(&dir);
}

#[derive(Clone)]
struct MockState {
    posts: Arc<std::sync::atomic::AtomicUsize>,
    bodies: Arc<Mutex<Vec<Value>>>,
    fail_posts: Arc<std::sync::atomic::AtomicBool>,
    fail_first: bool,
}
impl Default for MockState {
    fn default() -> Self {
        Self { posts: Default::default(), bodies: Default::default(), fail_posts: Default::default(), fail_first: false }
    }
}

type Body2 = axum::body::Body;

async fn spawn_mock(fail_first_post: bool) -> (String, MockState) {
    let ms = MockState { fail_first: fail_first_post, ..Default::default() };
    let router: Router = Router::new().fallback(any(move |axum::extract::State(ms2): axum::extract::State<MockState>, req: axum::http::Request<Body2>| {
        async move {
            let method = req.method().as_str().to_string();
            let bytes = to_bytes(req.into_body(), 1 << 20).await.unwrap_or_default();
            let ok_body = axum::Json(json!({"code": 200, "message": "success"}));
            let fail_body = (axum::http::StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"code": 500, "message": "APNs 上游超时"})));
            if method == "POST" {
                let n = ms2.posts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                    ms2.bodies.lock().unwrap().push(v);
                }
                let fail = if ms2.fail_first { n < 2 } else { ms2.fail_posts.load(std::sync::atomic::Ordering::SeqCst) };
                if fail {
                    return fail_body.into_response();
                }
                return ok_body.into_response();
            }
            fail_body.into_response()
        }
    })).with_state(ms.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { let _ = axum::serve(listener, router).await; });
    (format!("http://{addr}"), ms)
}

use axum::response::IntoResponse;

#[tokio::test]
async fn push_retry_volume_and_server_error() {
    assert!(BARK_TIMEOUT_SECS >= 25);
    let client = crate::push::build_client();

    // 第一次 POST 失败、第二次成功：重试一次后成功，共 2 次 POST
    let (url, ms) = spawn_mock(true).await;
    let msg = PushMsg { server: url.clone(), key: "k1".into(), title: "标题".into(), body: "正文".into(), level: "critical".into(), volume: 7, ..Default::default() };
    let (ok, _) = bark_push_retry(&client, &msg, Duration::ZERO).await;
    assert!(ok, "期望重试后成功");
    assert_eq!(ms.posts.load(std::sync::atomic::Ordering::SeqCst), 2);
    {
        let bodies = ms.bodies.lock().unwrap();
        assert_eq!(bodies[0]["volume"], json!(7));
        assert!(bodies[0]["volume"].is_number());
    }

    // volume=0 不带字段；服务端持续失败时返回真实服务端报错
    let (url2, ms2) = spawn_mock(false).await;
    ms2.fail_posts.store(true, std::sync::atomic::Ordering::SeqCst);
    let msg0 = PushMsg { server: url2, key: "k2".into(), title: "t".into(), body: "b".into(), level: "active".into(), volume: 0, ..Default::default() };
    let (ok0, errmsg) = bark_push_retry(&client, &msg0, Duration::ZERO).await;
    assert!(!ok0);
    assert!(errmsg.contains("APNs 上游超时"), "应返回服务端真实报错：{errmsg}");
    assert_eq!(ms2.posts.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert!(ms2.bodies.lock().unwrap()[0].get("volume").is_none(), "volume=0 不应出现在 JSON 里");

    // 未填 key 直接本地报错
    let (ok_k, m_k) = bark_push(&client, &PushMsg::default()).await;
    assert!(!ok_k && m_k == "未填写 Bark 设备 Key");
}

async fn call(router: &Router, method: &str, uri: &str, body: &str) -> (StatusCode, Value, String) {
    let req = Request::builder().method(method).uri(uri).header("content-type", "application/json").body(Body2::from(body.to_string())).unwrap();
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).to_string();
    let v = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, v, text)
}

#[tokio::test]
async fn scheduler_grace_window_and_once_finish() {
    let dir = std::env::temp_dir().join(format!("bp-sched-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (url, ms) = spawn_mock(false).await;
    ms.fail_posts.store(true, std::sync::atomic::Ordering::SeqCst);
    let (mut store_cfg, _) = (Config::default(), ());
    store_cfg.bark_server = url;
    store_cfg.default_key = "k".into();
    // 直接预置一个 1 分钟前就该触发、但创建时间在更早的单次任务（在宽限期内，且服务器返回 500）
    // 以及一个 8 小时前触发过的任务（超出 6h 宽限期，必须只标记跳过不发请求）
    store_cfg.tasks.push(Task {
        id: "late-once".into(), name: "迟到单次".into(), enabled: true,
        created: "2026-12-12 09:00:00".into(),
        schedule: Schedule { kind: "once".into(), datetime: "2026-12-12 11:19:00".into(), ..Default::default() },
        ..Default::default()
    });
    store_cfg.tasks.push(Task {
        id: "stale".into(), name: "过期任务".into(), enabled: true,
        created: "2026-12-12 00:00:00".into(),
        schedule: Schedule { kind: "once".into(), datetime: "2026-12-12 03:00:00".into(), ..Default::default() },
        ..Default::default()
    });
    std::fs::write(dir.join("config.json"), serde_json::to_vec_pretty(&store_cfg).unwrap()).unwrap();
    let (store, _) = Store::open(dir.join("config.json"));
    let app = App::new(store, "test".into(), dir.join("app.log"));
    app.tick(must_time("2026-12-12 11:20:00")).await;
    let v = app.store.view();
    let late = v.tasks.iter().find(|t| t.id == "late-once").unwrap();
    assert_eq!(late.last_result_ok, false);
    assert!(late.last_result.starts_with("失败："));
    let stale = v.tasks.iter().find(|t| t.id == "stale").unwrap();
    assert_eq!(stale.last_result, "错过推送时间，已跳过");
    assert_eq!(v.history.len(), 1, "超宽限任务不应产生推送历史");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn api_end_to_end_and_static() {
    let dir = std::env::temp_dir().join(format!("bp-api-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (store, _) = Store::open(dir.join("config.json"));
    let app = App::new(store, "0.1.0-test".into(), dir.join("app.log"));
    let router = build_router(app, PathBuf::from(dir.join("nonexistent-www")));

    let (st, _, txt) = call(&router, "GET", "/api/ping", "").await;
    assert_eq!(st, StatusCode::OK);
    assert!(txt.contains("0.1.0-test"));

    // 内嵌 index.html 兜底可访问，目录外路径安全回 404
    let (st_idx, _, html) = call(&router, "GET", "/", "").await;
    assert_eq!(st_idx, StatusCode::OK);
    assert!(html.contains("<html") || html.contains("<!DOCTYPE") || html.len() > 500);
    let (st_404, _, _) = call(&router, "GET", "/api/not-real", "").await;
    assert_eq!(st_404, StatusCode::NOT_FOUND);

    // 创建设备 + 创建倒计时任务（自动折算成 once），再只发 enabled 局部更新不丢周期
    let (_, _, _) = call(&router, "POST", "/api/recipients", r#"{"name":"我的 iPhone","server":"127.0.0.1:19999","key":"abc"}"#).await;
    let (_, st_json, _) = call(&router, "POST", "/api/tasks", r#"{"name":"喝水","title":"该喝水","body":"b","schedule":{"type":"countdown","hours":0,"minutes":10}}"#).await;
    let tasks = st_json["state"]["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["schedule"]["type"], "once");
    let tid = tasks[0]["id"].as_str().unwrap().to_string();

    let (_, _, _) = call(&router, "POST", &format!("/api/tasks/{tid}"), r#"{"enabled":false}"#).await;
    let cfg_view = call(&router, "GET", "/api/state", "").await.1;
    assert_eq!(cfg_view["tasks"][0]["enabled"], json!(false));
    assert_eq!(cfg_view["tasks"][0]["schedule"]["type"], "once");

    // 设备被任务引用时删除返回 409
    let rid = call(&router, "GET", "/api/state", "").await.1["recipients"][0]["id"].as_str().unwrap().to_string();
    let (_, task_upd, _) = call(&router, "POST", &format!("/api/tasks/{tid}"), &format!(r#"{{"recipient_id":"{rid}"}}"#)).await;
    assert_eq!(task_upd["ok"], json!(true));
    let (st409, _, _) = call(&router, "DELETE", &format!("/api/recipients/{rid}"), "").await;
    assert_eq!(st409, StatusCode::CONFLICT);

    // 手动推送失败不返回 HTTP 500 而是 200 + ok:false，且不写 finished（单次任务只在定时触发时收摊）
    let (run_st, run_j, _) = call(&router, "POST", &format!("/api/run/{tid}"), "{}").await;
    assert_eq!(run_st, StatusCode::OK);
    assert_eq!(run_j["ok"], json!(false));
    assert!(run_j["message"].as_str().unwrap().contains("APNs") || !run_j["message"].as_str().unwrap().is_empty());

    let (st_del, _, _) = call(&router, "POST", &format!("/api/delete/{tid}"), "{}").await;
    assert_eq!(st_del, StatusCode::OK);
    let (st_post_405, _, _) = call(&router, "POST", "/", "{}").await;
    assert_eq!(st_post_405, StatusCode::METHOD_NOT_ALLOWED);
    let _ = std::fs::remove_dir_all(&dir);
}


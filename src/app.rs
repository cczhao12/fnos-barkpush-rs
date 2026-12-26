use crate::model::{add_history, find_task, now_ts, resolve_target, History, StateResp, Task, TaskView, TS_FMT};
use crate::push::{bark_push, bark_push_retry, render_template, PushMsg, DEFAULT_RETRY_DELAY};
use crate::schedule::{next_occurrence, prev_occurrence, parse_datetime, format_ts};
use crate::store::Store;
use chrono::{DateTime, Duration, Local};
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

pub const GRACE_WINDOW_HOURS: i64 = 6;

pub struct App {
    pub store: Arc<Store>,
    pub version: String,
    pub http: reqwest::Client,
    pub retry_delay: StdDuration,
    pub log_path: PathBuf,
    log_mu: Mutex<()>,
    inflight: Mutex<HashSet<String>>,
}

struct InflightGuard<'a> {
    set: &'a Mutex<HashSet<String>>,
    id: String,
}

impl Drop for InflightGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut s) = self.set.lock() {
            s.remove(&self.id);
        }
    }
}

impl App {
    pub fn new(store: Store, version: String, log_path: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            store: Arc::new(store),
            version,
            http: crate::push::build_client(),
            retry_delay: DEFAULT_RETRY_DELAY,
            log_path,
            log_mu: Mutex::new(()),
            inflight: Mutex::new(HashSet::new()),
        })
    }

    pub fn log(&self, msg: &str) {
        let _guard = self.log_mu.lock().ok();
        let line = format!("{} - {}\n", now_ts(), msg);
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&self.log_path) {
            let _ = f.write_all(line.as_bytes());
        }
        if std::env::var("BARKPUSH_DEBUG").map(|v| !v.trim().is_empty()).unwrap_or(false) {
            eprintln!("{line}");
        }
    }

    pub fn snapshot(&self) -> StateResp {
        let cfg = self.store.view();
        let now = Local::now();
        let tasks = cfg
            .tasks
            .iter()
            .map(|t| {
                let next_run = if t.enabled {
                    next_occurrence(t, now).map(format_ts).unwrap_or_default()
                } else {
                    String::new()
                };
                let (_, _, who) = resolve_target(&cfg, t);
                TaskView { task: t.clone(), next_run, recipient_name: who }
            })
            .collect();
        StateResp {
            version: self.version.clone(),
            now: now.format(TS_FMT).to_string(),
            bark_server: cfg.bark_server.clone(),
            default_key: cfg.default_key.clone(),
            recipients: cfg.recipients.clone(),
            tasks,
            history: cfg.history.clone(),
        }
    }

    /// 先落一条「推送中」占位再发网络请求，防止慢请求期间被下一轮重复触发。
    pub async fn run_task(&self, t: &Task, reason: &str) -> (bool, String) {
        {
            let mut set = self.inflight.lock().unwrap_or_else(|e| e.into_inner());
            if !set.insert(t.id.clone()) {
                return (false, "任务正在推送中".to_string());
            }
        }
        let _guard = InflightGuard { set: &self.inflight, id: t.id.clone() };

        let now = Local::now();
        let stamp = now.format(TS_FMT).to_string();
        let id = t.id.clone();
        let _ = self.store.mutate(|c| {
            if let Some(x) = c.tasks.iter_mut().find(|x| x.id == id) {
                x.last_run = stamp.clone();
                x.last_result = "推送中…".to_string();
                x.last_result_ok = false;
            }
        });

        let cfg = self.store.view();
        let (server, key, recipient_name) = resolve_target(&cfg, t);
        let mut title = render_template(&t.title);
        if title.is_empty() {
            title = "Bark 定时推送".to_string();
        }
        let body = render_template(&t.body);

        let msg_req = PushMsg {
            server,
            key,
            title: title.clone(),
            body: body.clone(),
            level: t.level.clone(),
            group: t.group.clone(),
            sound: t.sound.clone(),
            icon: t.icon.clone(),
            volume: t.volume,
        };
        let (ok, msg) = if reason == "定时" {
            bark_push_retry(&self.http, &msg_req, self.retry_delay).await
        } else {
            bark_push(&self.http, &msg_req).await
        };

        let result = if ok { format!("成功：{msg}") } else { format!("失败：{msg}") };
        let disable_once = reason == "定时" && t.schedule.kind == "once";
        let short_body: String = body.chars().take(200).collect();
        let hist = History {
            time: stamp.clone(),
            task: t.name.clone(),
            title: title.clone(),
            body: short_body,
            level: t.level.clone(),
            recipient: recipient_name,
            ok,
            message: msg.clone(),
            reason: reason.to_string(),
        };
        let id2 = t.id.clone();
        let stamp2 = stamp.clone();
        let result2 = result.clone();
        let _ = self.store.mutate(move |c| {
            if let Some(x) = c.tasks.iter_mut().find(|x| x.id == id2) {
                x.last_run = stamp2;
                x.last_result = result2;
                x.last_result_ok = ok;
                if disable_once {
                    x.enabled = false;
                    x.finished = true;
                }
            }
            add_history(c, hist);
        });

        self.log(&format!("推送[{reason}] {} -> {msg}", t.name));
        (ok, msg)
    }

    pub async fn run_by_id(&self, id: &str, reason: &str) -> Option<(bool, String)> {
        let cfg = self.store.view();
        let t = find_task(&cfg, id)?.clone();
        Some(self.run_task(&t, reason).await)
    }

    /// 一轮调度检查（每 15 秒调用一次）。
    pub async fn tick(&self, now: DateTime<Local>) {
        let cfg = self.store.view();
        for t in cfg.tasks.iter().filter(|t| t.enabled) {
            let Some(prev) = prev_occurrence(t, now) else { continue };
            // 任务是在这个触发时刻之后才建好的，不补推这一轮
            if let Some(created) = parse_datetime(&t.created) {
                if created > prev {
                    continue;
                }
            }
            if let Some(last) = parse_datetime(&t.last_run) {
                if last >= prev {
                    continue;
                }
            }
            if now.signed_duration_since(prev) > Duration::hours(GRACE_WINDOW_HOURS) {
                let stamp = now.format(TS_FMT).to_string();
                let id = t.id.clone();
                let _ = self.store.mutate(|c| {
                    if let Some(x) = c.tasks.iter_mut().find(|x| x.id == id) {
                        x.last_run = stamp;
                        x.last_result = "错过推送时间，已跳过".to_string();
                        x.last_result_ok = false;
                    }
                });
                self.log(&format!("跳过 {}：错过 {}", t.name, prev.format(TS_FMT)));
                continue;
            }
            self.run_task(t, "定时").await;
        }
    }
}

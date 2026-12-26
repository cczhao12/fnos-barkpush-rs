use crate::model::{valid_level, DEFAULT_SERVER};
use crate::schedule::weekday_mon;
use chrono::{DateTime, Local};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::time::Duration;

/// bark-server 转发 APNs 最多等 20 秒才返回 500，客户端超时必须更长才能拿到服务端真实报错。
pub const BARK_TIMEOUT_SECS: u64 = 30;
pub const DEFAULT_RETRY_DELAY: Duration = Duration::from_secs(3);

pub fn normalize_server(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() {
        return DEFAULT_SERVER.to_string();
    }
    let lower = t.to_ascii_lowercase();
    let with_scheme = if !lower.starts_with("http://") && !lower.starts_with("https://") {
        format!("https://{t}")
    } else {
        t.to_string()
    };
    with_scheme.trim_end_matches('/').to_string()
}

pub fn build_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(BARK_TIMEOUT_SECS))
        .build()
        .expect("reqwest client")
}

pub fn render_template_at(s: &str, now: DateTime<Local>, host: &str) -> String {
    let wd = ["一", "二", "三", "四", "五", "六", "日"][weekday_mon(&now)];
    s.replace("{{date}}", &now.format("%Y-%m-%d").to_string())
        .replace("{{time}}", &now.format("%H:%M").to_string())
        .replace("{{datetime}}", &now.format("%Y-%m-%d %H:%M").to_string())
        .replace("{{weekday}}", &format!("星期{wd}"))
        .replace("{{host}}", host)
}

pub fn local_hostname() -> String {
    if let Ok(h) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
        let h = h.trim();
        if !h.is_empty() {
            return h.to_string();
        }
    }
    if let Ok(h) = std::env::var("HOSTNAME") {
        if !h.trim().is_empty() {
            return h;
        }
    }
    "fnOS".to_string()
}

pub fn render_template(s: &str) -> String {
    render_template_at(s, Local::now(), &local_hostname())
}

#[derive(Clone, Debug, Default)]
pub struct PushMsg {
    pub server: String,
    pub key: String,
    pub title: String,
    pub body: String,
    pub level: String,
    pub group: String,
    pub sound: String,
    pub icon: String,
    pub volume: i32,
}

#[derive(Deserialize)]
struct BarkResp {
    #[serde(default)]
    code: i64,
    #[serde(default)]
    message: String,
}

fn hex_upper(b: u8) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    format!("{}{}", HEX[(b >> 4) as usize] as char, HEX[(b & 0xF) as usize] as char)
}

/// 路径段转义：空格编成 %20，保留字符全部转义，避免标题里的斜杠破坏 URL 层级。
fn escape_segment(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&hex_upper(*b));
        }
    }
    out
}

fn escape_query(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        if *b == b' ' {
            out.push('+');
        } else if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&hex_upper(*b));
        }
    }
    out
}

async fn body_text_limited(resp: reqwest::Response, limit: usize) -> (reqwest::StatusCode, Vec<u8>) {
    let status = resp.status();
    let mut data = Vec::new();
    let mut resp = resp;
    while data.len() < limit {
        match resp.chunk().await {
            Ok(Some(part)) => {
                let remain = limit - data.len();
                data.extend_from_slice(&part[..part.len().min(remain)]);
            }
            _ => break,
        }
    }
    (status, data)
}

fn status_text(status: reqwest::StatusCode) -> String {
    match status.canonical_reason() {
        Some(r) if !r.is_empty() => format!("{} {}", status.as_u16(), r),
        _ => status.as_u16().to_string(),
    }
}

/// 优先 POST {server}/push（JSON），失败回退旧版 GET 路径。volume 只有 1..=10 才带且是数字。
pub async fn bark_push(client: &reqwest::Client, m: &PushMsg) -> (bool, String) {
    let key = m.key.trim().to_string();
    if key.is_empty() {
        return (false, "未填写 Bark 设备 Key".to_string());
    }
    let level = if valid_level(&m.level) { m.level.as_str() } else { "active" };
    let base = normalize_server(&m.server);

    let mut payload = Map::new();
    payload.insert("device_key".into(), Value::String(key.clone()));
    payload.insert("title".into(), Value::String(m.title.clone()));
    payload.insert("body".into(), Value::String(m.body.clone()));
    payload.insert("level".into(), Value::String(level.to_string()));
    if !m.group.is_empty() {
        payload.insert("group".into(), Value::String(m.group.clone()));
    }
    if !m.sound.is_empty() {
        payload.insert("sound".into(), Value::String(m.sound.clone()));
    }
    if !m.icon.is_empty() {
        payload.insert("icon".into(), Value::String(m.icon.clone()));
    }
    if (1..=10).contains(&m.volume) {
        payload.insert("volume".into(), Value::from(m.volume));
    }

    let post_req = client
        .post(format!("{base}/push"))
        .header("Content-Type", "application/json; charset=utf-8")
        .header("User-Agent", "barkpush-fnos/2.0")
        .json(&Value::Object(payload))
        .send()
        .await;

    let last_err = match post_req {
        Ok(resp) => {
            let (status, raw) = body_text_limited(resp, 64 * 1024).await;
            if let Ok(r) = serde_json::from_slice::<BarkResp>(&raw) {
                if r.code == 200 {
                    return (true, "推送成功".to_string());
                }
                if !r.message.is_empty() { r.message } else { status_text(status) }
            } else {
                status_text(status)
            }
        }
        Err(e) => e.to_string(),
    };

    // 回退 GET：查询参数按字母序排列（与 Go url.Values.Encode 一致）
    let mut q: Vec<(&str, String)> = vec![("level", level.to_string())];
    if !m.group.is_empty() {
        q.push(("group", m.group.clone()));
    }
    if !m.sound.is_empty() {
        q.push(("sound", m.sound.clone()));
    }
    if !m.icon.is_empty() {
        q.push(("icon", m.icon.clone()));
    }
    if (1..=10).contains(&m.volume) {
        q.push(("volume", m.volume.to_string()));
    }
    q.sort_by(|a, b| a.0.cmp(b.0));
    let qs = q.iter().map(|(k, v)| format!("{}={}", k, escape_query(v))).collect::<Vec<_>>().join("&");
    let url = format!(
        "{}/{}/{}/{}?{}",
        base,
        escape_segment(&key),
        escape_segment(&m.title),
        escape_segment(&m.body),
        qs
    );

    match client.get(&url).header("User-Agent", "barkpush-fnos/2.0").send().await {
        Ok(resp) => {
            let (status, raw) = body_text_limited(resp, 64 * 1024).await;
            if let Ok(r) = serde_json::from_slice::<BarkResp>(&raw) {
                if r.code == 200 {
                    return (true, "推送成功".to_string());
                }
                if !r.message.is_empty() {
                    return (false, r.message);
                }
            }
            if !last_err.is_empty() {
                (false, last_err)
            } else {
                (false, format!("推送失败（HTTP {}）", status_text(status)))
            }
        }
        Err(e) => {
            let emsg = e.to_string();
            if !last_err.is_empty() {
                (false, format!("{emsg}（POST 结果：{last_err}）"))
            } else {
                (false, emsg)
            }
        }
    }
}

/// 定时任务专用：首次失败后隔 retry_delay 自动重试一次（手动推送和测试不重试）。
pub async fn bark_push_retry(client: &reqwest::Client, m: &PushMsg, retry_delay: Duration) -> (bool, String) {
    let (ok, msg) = bark_push(client, m).await;
    if ok {
        return (true, msg);
    }
    if !retry_delay.is_zero() {
        tokio::time::sleep(retry_delay).await;
    }
    bark_push(client, m).await
}
